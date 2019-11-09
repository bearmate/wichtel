use lettre::{
    smtp::{authentication, ConnectionReuseParameters},
    SmtpClient, Transport,
};
use lettre_email::Email;
use rand::prelude::*;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{prelude::*, BufReader};

macro_rules! unwrap_or_exit {
    ($expression:expr, $fail_msg:expr) => {
        match $expression {
            Ok(x) => x,
            Err(_) => {
                eprintln!($fail_msg);
                std::process::exit(1)
            }
        }
    };
}

#[derive(Serialize, Deserialize, Debug)]
struct Configuration {
    name: String,
    mail: String,
    subject: String,
    domain: String,
    #[serde(rename = "userName")]
    user_name: String,
    password: String,
    #[serde(rename = "smtpUtf8")]
    smtp_utf8: bool,
    #[serde(rename = "authenticationMechanism")]
    authentication_mechanism: ConfigAuthenticationMechanism,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
enum ConfigAuthenticationMechanism {
    #[serde(rename = "login")]
    Login,
    #[serde(rename = "plain")]
    Plain,
    #[serde(rename = "xoauth2")]
    Xoauth2,
}

impl Into<authentication::Mechanism> for ConfigAuthenticationMechanism {
    fn into(self) -> authentication::Mechanism {
        use ConfigAuthenticationMechanism::*;
        match self {
            Login => authentication::Mechanism::Login,
            Plain => authentication::Mechanism::Plain,
            Xoauth2 => authentication::Mechanism::Xoauth2,
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
struct Members {
    members: Vec<Member>,
}

#[derive(Serialize, Deserialize, Debug)]
struct Member {
    #[serde(rename = "firstName")]
    first_name: String,
    #[serde(rename = "lastName")]
    last_name: String,
    family: String,
    mail: String,
}

fn load_config() -> Configuration {
    let config = unwrap_or_exit!(File::open("config.json"), "Could not open config.json");
    let config = unwrap_or_exit!(
        serde_json::from_reader(BufReader::new(config)),
        "Could not parse config.json"
    );
    config
}

fn load_members() -> Members {
    let members = unwrap_or_exit!(File::open("members.json"), "Could not open members.json");
    let members = unwrap_or_exit!(
        serde_json::from_reader(BufReader::new(members)),
        "Could not parse members.json"
    );
    members
}

fn load_template() -> String {
    let mut template = unwrap_or_exit!(File::open("template.txt"), "Could not open template.txt");
    let mut buffer = String::new();
    unwrap_or_exit!(
        template.read_to_string(&mut buffer),
        "Could not read template.txt"
    );
    buffer
}

fn meets_requirements<'a, I>(schedule: I) -> bool
where
    I: Iterator<Item = (&'a Member, &'a Member)>,
{
    for (wichtel, partner) in schedule {
        if wichtel.family == partner.family {
            return false;
        }
    }
    true
}

fn calculate_wichtel_schedule(member: &[Member]) -> Vec<(&Member, &Member)> {
    let mut rng = rand::thread_rng();

    let mut wichtel: Vec<&Member> = member.iter().collect();
    let mut partner: Vec<&Member> = wichtel.clone();

    for _ in 0..1000000 {
        wichtel.shuffle(&mut rng);
        partner.shuffle(&mut rng);

        let schedule = wichtel.iter().map(|w| *w).zip(partner.iter().map(|p| *p));
        if meets_requirements(schedule.clone()) {
            return schedule.collect();
        }
    }

    eprintln!("Could not determine member permutation fitting all requirements");
    std::process::exit(1);
}

fn get_mail_from_template(
    wichtel: &Member,
    partner: &Member,
    config: &Configuration,
    template: &str,
) -> String {
    let mut text = template.to_string();
    text = text.replace("{{sender}}", &config.name);
    text = text.replace("{{receiver}}", &wichtel.first_name);
    text = text.replace("{{partner}}", &partner.first_name);
    text
}

fn send_mails(mails: Vec<(&Member, String)>, config: &Configuration) {
    println!("Creating SMTP client");

    let mut mailer = SmtpClient::new_simple(&config.domain)
        .expect("Failed to create SMTP client")
        .credentials(authentication::Credentials::new(
            config.user_name.clone(),
            config.password.clone(),
        ))
        .smtp_utf8(config.smtp_utf8)
        .authentication_mechanism(config.authentication_mechanism.clone().into())
        .connection_reuse(ConnectionReuseParameters::ReuseUnlimited)
        .transport();

    for (receiver, text) in mails {
        let mut full_name = receiver.first_name.clone();
        full_name += " ";
        full_name += &receiver.last_name;

        println!("Sending mail to {}", full_name);

        if receiver.mail.is_empty() {
            eprintln!(
                "Warning: {} is missing an email address - Skipped",
                full_name
            );
            continue;
        }

        let email = Email::builder()
            .to((&receiver.mail, &full_name))
            .from((&config.mail, &config.name))
            .subject(&config.subject)
            .text(text)
            .build();

        if !email.is_ok() {
            eprintln!(
                "Warning: generated email for {} is not valid - Skipped",
                full_name
            );
            continue;
        }
        let email = email.unwrap();

        if let Err(err) = mailer.send(email.into()) {
            eprintln!("Warning: Failed to send Mail: {}", err);
        }
    }

    mailer.close();
}

fn main() {
    let config = load_config();
    let members = load_members();
    let template = load_template();

    let wichtel_schedule = calculate_wichtel_schedule(&members.members);

    let mut mails = Vec::new();
    for (wichtel, partner) in wichtel_schedule {
        let mail = get_mail_from_template(wichtel, partner, &config, &template);
        mails.push((wichtel, mail));
    }

    send_mails(mails, &config);
}

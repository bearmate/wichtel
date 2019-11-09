use lettre::{
    smtp::{authentication, ClientSecurity, ConnectionReuseParameters},
    ClientTlsParameters, SmtpClient, SmtpTransport, Transport,
};
use lettre_email::Email;
use log::info;
use native_tls::TlsConnector;
use rand::prelude::*;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{prelude::*, BufReader};

macro_rules! unwrap_or_exit {
    ($expression:expr, $fail_msg:expr) => {
        match $expression {
            Ok(x) => x,
            Err(err) => {
                eprintln!("{}: {}", $fail_msg, err);
                std::process::exit(1)
            }
        }
    };
}

/// The wichtel configuration.
///
/// Combines information about the SMTP server to connect to as well as some
/// informations about the sender and the subject of the generated mails
#[derive(Serialize, Deserialize, Debug, Clone)]
struct Configuration {
    /// Name of the sender
    name: String,
    /// email address of the sender
    email: String,
    /// subject for the generated mail addresses
    subject: Option<String>,
    /// SMTP server domain name
    server: String,
    /// SMTP port to connect to
    port: u16,
    /// SMTP server user name
    #[serde(rename = "userName")]
    user_name: Option<String>,
    /// SMTP server password
    password: Option<String>,
    /// SMTP server authentication mechanism
    #[serde(rename = "authentication")]
    authentication_mechanism: ConfigAuthenticationMechanism,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
enum ConfigAuthenticationMechanism {
    /// use only for outlook
    #[serde(rename = "login")]
    Login,
    /// plain authentication mechanism
    #[serde(rename = "plain")]
    Plain,
    /// authenticate with XOAuth2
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

/// Members of the "Julklapp"
#[derive(Serialize, Deserialize, Debug)]
struct Members {
    members: Vec<Member>,
}

/// Member of the "Julklapp"
#[derive(Serialize, Deserialize, Debug)]
struct Member {
    /// First name of the member
    #[serde(rename = "firstName")]
    first_name: String,
    /// Last name of the member
    #[serde(rename = "lastName")]
    last_name: String,
    /// Family name - arbitrary name to group the members.
    /// Members with the same family will not be matched with each other.
    family: String,
    /// Email address of the member
    email: String,
}

/// Load configuration from config.json
fn load_config() -> Configuration {
    let config = unwrap_or_exit!(File::open("config.json"), "Could not open config.json");
    let config = unwrap_or_exit!(
        serde_json::from_reader(BufReader::new(config)),
        "Could not parse config.json"
    );
    config
}

/// Load member list from members.json
fn load_members() -> Members {
    let members = unwrap_or_exit!(File::open("members.json"), "Could not open members.json");
    let members = unwrap_or_exit!(
        serde_json::from_reader(BufReader::new(members)),
        "Could not parse members.json"
    );
    members
}

/// Load email text template from template.txt
fn load_template() -> String {
    let mut template = unwrap_or_exit!(File::open("template.txt"), "Could not open template.txt");
    let mut buffer = String::new();
    unwrap_or_exit!(
        template.read_to_string(&mut buffer),
        "Could not read template.txt"
    );
    buffer
}

/// Validates if the calculated schedule meets all requirements.
/// * A wichtel and the according partner should not have the same "family"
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

/// Calculated random schedules until a schedule meets all requirements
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

/// replace "sender", "receiver" and "partner" in the email template text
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

/// request a input from stdin
fn request_input(requested: &str) -> String {
    loop {
        print!("Enter {}: ", requested);
        std::io::stdout().flush().unwrap();
        let mut buffer = String::new();
        if std::io::stdin().read_line(&mut buffer).is_err() {
            continue;
        }
        if let Some('\n') = buffer.chars().next_back() {
            buffer.pop();
        }
        if let Some('\r') = buffer.chars().next_back() {
            buffer.pop();
        }
        break buffer;
    }
}

/// request a password from stdin
fn request_password() -> String {
    loop {
        if let Ok(password) = rpassword::read_password_from_tty(Some("Enter password: ")) {
            break password;
        }
    }
}

/// creates the configuration for the SMTP connection
fn create_smtp_transporter(config: &Configuration) -> SmtpTransport {
    let user_name = config
        .user_name
        .clone()
        .unwrap_or_else(|| request_input("user name"));
    let password = config
        .password
        .clone()
        .unwrap_or_else(|| request_password());

    // TLS is according to SmtpClient::new_simple but with custom port
    let tls_connector = TlsConnector::builder()
        .min_protocol_version(Some(lettre::smtp::client::net::DEFAULT_TLS_PROTOCOLS[0]))
        .build()
        .expect("Failed to create TLS connector");
    let tls_params = ClientTlsParameters::new(config.server.clone(), tls_connector);
    SmtpClient::new(
        (config.server.as_str(), config.port),
        ClientSecurity::Opportunistic(tls_params),
    )
    .expect("Failed to create SMTP client")
    .credentials(authentication::Credentials::new(user_name, password))
    .authentication_mechanism(config.authentication_mechanism.clone().into())
    .connection_reuse(ConnectionReuseParameters::ReuseUnlimited)
    .transport()
}

/// Sends the mails to the members
fn send_mails(mails: Vec<(&Member, String)>, config: &Configuration) {
    println!("Creating SMTP client");

    let mut mailer = create_smtp_transporter(config);

    for (receiver, text) in mails {
        let mut full_name = receiver.first_name.clone();
        full_name += " ";
        full_name += &receiver.last_name;

        println!("Sending mail to {}", full_name);

        if receiver.email.is_empty() {
            eprintln!(
                "Warning: {} is missing an email address - Skipped",
                full_name
            );
            continue;
        }

        let subject = config
            .subject
            .clone()
            .unwrap_or_else(|| request_input("email subject"));

        let email = Email::builder()
            .to((&receiver.email, &full_name))
            .from((&config.email, &config.name))
            .subject(&subject)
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
    env_logger::init();

    let config = load_config();
    let members = load_members();
    let template = load_template();

    let wichtel_schedule = calculate_wichtel_schedule(&members.members);

    let mut mails = Vec::new();
    for (wichtel, partner) in wichtel_schedule {
        info!(
            "{} is Wichtel for {}",
            wichtel.first_name, partner.first_name
        );

        let mail = get_mail_from_template(wichtel, partner, &config, &template);
        mails.push((wichtel, mail));
    }

    send_mails(mails, &config);
}

use lettre::{
    smtp::{authentication, ClientSecurity, ConnectionReuseParameters},
    ClientTlsParameters, SmtpClient, SmtpTransport, Transport,
};
use lettre_email::Email;
use log::info;
use native_tls::TlsConnector;
use rand::prelude::*;
use rand::SeedableRng;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{prelude::*, BufReader};
use std::path::{Path, PathBuf};
use structopt::StructOpt;

macro_rules! unwrap_or_exit {
    ($expression:expr, $($arg:tt)*) => {
        match $expression {
            Ok(x) => x,
            Err(err) => {
                eprint!($($arg)*);
                eprintln!(": {}", err);
                std::process::exit(1)
            }
        }
    };
}

#[derive(Debug, StructOpt)]
#[structopt(
    name = "wichtel",
    about = "A command line application for Julklapp organization."
)]
struct CmdLineArgs {
    /// Configuration file
    #[structopt(short, long, parse(from_os_str), default_value = "config.json")]
    config: PathBuf,

    /// Member list file
    #[structopt(short, long, parse(from_os_str), default_value = "members.json")]
    members: PathBuf,

    /// Send mails only to these members
    #[structopt(short, long)]
    filter: Option<Vec<String>>,

    /// Seed for the rng
    #[structopt(short, long)]
    seed: Option<u64>,

    /// Initial wait time for each mail in seconds
    #[structopt(short, long, default_value = "2.0")]
    wait: f32,

    /// Retries for failed mails with doubled wait time
    #[structopt(short, long, default_value = "2")]
    retries: u16,

    /// Email template text
    #[structopt(default_value = "template.txt")]
    template: PathBuf,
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
fn load_config(path: &Path) -> Configuration {
    let config = unwrap_or_exit!(
        File::open(path),
        "Could not open {}",
        path.to_string_lossy()
    );
    let config = unwrap_or_exit!(
        serde_json::from_reader(BufReader::new(config)),
        "Could not parse {}",
        path.to_string_lossy()
    );
    config
}

/// Load member list from members.json
fn load_members(path: &Path) -> Members {
    let members = unwrap_or_exit!(
        File::open(path),
        "Could not open {}",
        path.to_string_lossy()
    );
    let members = unwrap_or_exit!(
        serde_json::from_reader(BufReader::new(members)),
        "Could not parse {}",
        path.to_string_lossy()
    );
    members
}

/// Load email text template from template.txt
fn load_template(path: &Path) -> String {
    let mut template = unwrap_or_exit!(
        File::open(path),
        "Could not open {}",
        path.to_string_lossy()
    );
    let mut buffer = String::new();
    unwrap_or_exit!(
        template.read_to_string(&mut buffer),
        "Could not read {}",
        path.to_string_lossy()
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
fn calculate_wichtel_schedule(member: &[Member], seed: u64) -> Vec<(&Member, &Member)> {
    println!("Seed is {}", seed);
    let mut rng = rand::rngs::StdRng::seed_from_u64(seed);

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

/// Filters wichtel schedule for specific names
fn filter_wichtel_schedule(schedule: &mut Vec<(&Member, &Member)>, filter: &[String]) {
    let prev_len = schedule.len();
    *schedule = schedule
        .into_iter()
        .map(|x| *x)
        .filter(|(wichtel, _)| {
            let mut full_name = wichtel.first_name.clone();
            full_name += " ";
            full_name += &wichtel.last_name;
            filter.contains(&wichtel.first_name) || filter.contains(&full_name)
        })
        .collect();
    if prev_len == schedule.len() {
        eprintln!("Warning: Filter was not applicable");
    }
}

/// replace "sender", "receiver" and "partner" in the email template text
fn get_mail_from_template(
    wichtel: &Member,
    partner: &Member,
    sender: &str,
    template: &str,
) -> String {
    info!("{} -> {}", wichtel.first_name, partner.first_name);

    let mut text = template.to_string();
    text = text.replace("{{sender}}", &sender);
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
fn send_mails(
    mails: Vec<(&Member, String)>,
    config: &Configuration,
    mut wait_time: f32,
    retries: u16,
) {
    println!("Creating SMTP client");
    let mut mailer = create_smtp_transporter(config);

    for (receiver, text) in mails {
        if receiver.email.is_empty() {
            eprintln!(
                "Warning: {} {} is missing an email address - Skipped",
                receiver.first_name, receiver.last_name
            );
            continue;
        }

        let mut full_name = receiver.first_name.clone();
        full_name += " ";
        full_name += &receiver.last_name;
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
        for i in 0..=retries {
            if i == 0 {
                print!("Sending mail to {}... ", full_name);
            } else {
                print!("Retrying sending mail to {} ({})...", full_name, i);
                wait_time += wait_time;
            }

            std::thread::sleep(std::time::Duration::from_secs_f32(wait_time));

            match mailer.send(email.clone().into()) {
                Ok(_) => {
                    println!("successfull!");
                    break;
                }
                Err(err) => {
                    println!("failed! ({})", err);
                    continue;
                }
            }
        }
    }

    mailer.close();
}

fn main() {
    env_logger::init();

    let args = CmdLineArgs::from_args();
    let config = load_config(&args.config);
    let members = load_members(&args.members);
    let template = load_template(&args.template);

    let seed = args.seed.unwrap_or_else(|| rand::thread_rng().gen());
    let mut wichtel_schedule = calculate_wichtel_schedule(&members.members, seed);

    if let Some(ref filter) = args.filter {
        filter_wichtel_schedule(&mut wichtel_schedule, filter);
    }

    let mut mails = Vec::new();
    for (wichtel, partner) in wichtel_schedule {
        let mail = get_mail_from_template(wichtel, partner, &config.name, &template);
        mails.push((wichtel, mail));
    }

    send_mails(mails, &config, args.wait, args.retries);
}

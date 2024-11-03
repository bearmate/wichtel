use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};
use log::{debug, trace};
use rand::prelude::*;
use rand::SeedableRng;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{prelude::*, BufReader};
use std::path::{Path, PathBuf};
use std::time::Duration;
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
    #[structopt(long, parse(from_os_str))]
    config: PathBuf,

    /// Participant list file
    #[structopt(long, parse(from_os_str))]
    participants: PathBuf,

    /// Send mails only to these members
    #[structopt(long)]
    filter: Option<Vec<String>>,

    /// Seed for the rng
    #[structopt(long)]
    seed: Option<u64>,

    /// Initial wait time for each mail in seconds
    #[structopt(long, default_value = "2.0")]
    wait: f32,

    /// Retries for failed mails with doubled wait time
    #[structopt(long, default_value = "2")]
    retries: u16,

    /// Name of the mail sender
    #[structopt(long)]
    name: String,

    /// Mail subject
    #[structopt(long)]
    subject: String,

    /// Do not actually send the mails
    #[structopt(long)]
    test: bool,

    /// Email template text
    #[structopt(long)]
    template: PathBuf,

    /// Output path for encyrpted Wichtel schedule
    #[structopt(long)]
    output: Option<PathBuf>,

    /// Path to the encrypted previous schedule which is used to avoid schedules with the same pairings
    #[structopt(long)]
    previous: Option<PathBuf>,

    /// Key to decrypt the previous schedule file
    #[structopt(long)]
    key: Option<u64>,
}

/// The wichtel configuration.
///
/// Combines information about the SMTP server to connect to as well as some
/// informations about the sender and the subject of the generated mails
#[derive(Serialize, Deserialize, Debug, Clone)]
struct Configuration {
    /// email address of the sender
    email: String,
    /// SMTP server domain name
    server: String,
    /// SMTP port to connect to (defaults to 587)
    port: Option<u16>,
    /// SMTP server user name
    #[serde(rename = "username")]
    user_name: Option<String>,
    /// SMTP server password
    password: Option<String>,
    /// SMTP encryption
    security: Encryption,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
enum Encryption {
    /// Establish SMTP communication with implicit SSL/TLS
    #[serde(rename = "SSL/TLS")]
    SslTls,
    /// Establish SMTP communication with STARTTLS
    #[serde(rename = "STARTTLS")]
    StartTls,
}

/// Members of the "Julklapp"
#[derive(Serialize, Deserialize, Debug)]
struct Members {
    members: Vec<Member>,
}

/// Member of the "Julklapp"
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone)]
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
/// * A wichtel and the according partner should not have been the same in the previous schedule
fn meets_requirements<'a, I>(
    schedule: I,
    previous_schedule: Option<&'_ Vec<(Member, Member)>>,
) -> bool
where
    I: Iterator<Item = (&'a Member, &'a Member)>,
{
    for (wichtel, partner) in schedule {
        if wichtel.family == partner.family {
            debug!(
                "Schedule denied: {} -> {} (same family)",
                wichtel.first_name, partner.first_name
            );
            return false;
        }

        if let Some(ref previous_schedule) = previous_schedule {
            if previous_schedule
                .iter()
                .find(|(prev_wichtel, prev_partner)| {
                    prev_wichtel.first_name == wichtel.first_name
                        && prev_wichtel.last_name == wichtel.last_name
                        && prev_partner.first_name == partner.first_name
                        && prev_partner.last_name == partner.last_name
                })
                .is_some()
            {
                debug!(
                    "Schedule denied: {} -> {} (previous schedule)",
                    wichtel.first_name, partner.first_name
                );
                return false;
            }
        }
    }
    true
}

/// Calculated random schedules until a schedule meets all requirements
fn calculate_wichtel_schedule<'a>(
    member: &'a [Member],
    seed: u64,
    previous_schedule: Option<&'_ Vec<(Member, Member)>>,
) -> Vec<(&'a Member, &'a Member)> {
    println!("Seed is {}", seed);
    let mut rng = rand::rngs::StdRng::seed_from_u64(seed);

    let mut wichtel: Vec<&Member> = member.iter().collect();
    let mut partner: Vec<&Member> = wichtel.clone();

    for _ in 0..1000000 {
        wichtel.shuffle(&mut rng);
        partner.shuffle(&mut rng);

        let schedule = wichtel.iter().map(|w| *w).zip(partner.iter().map(|p| *p));
        if meets_requirements(schedule.clone(), previous_schedule) {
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

/// Load wichtel schedule from a file
fn load_previous_schedule(path: &Path, key: Option<&str>) -> Vec<(Member, Member)> {
    let mut file = unwrap_or_exit!(
        File::open(path),
        "Could not open {}",
        path.to_string_lossy()
    );

    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .expect("Failed to read encrypted schedule file");

    if let Some(key) = key {
        bytes =
            simplecrypt::decrypt(&bytes, key.as_bytes()).expect("Failed to decrypt schedule file");
    }

    let text = String::from_utf8(bytes).expect("Failed to read schedule file (not valid UTF-8)");
    serde_json::from_str(&text).expect("Failed to deserialize previous schedule file")
}

/// Save wichtel schedule to a file
fn save_wichtel_schedule(schedule: &Vec<(&Member, &Member)>, path: &Path, key: &str) {
    let text = serde_json::to_string(schedule).expect("Failed to serialize schedule");
    let encrypted_schedule = simplecrypt::encrypt(text.as_bytes(), key.as_bytes());

    let mut file = unwrap_or_exit!(
        File::create(path),
        "Could not create {}",
        path.to_string_lossy()
    );

    file.write_all(&encrypted_schedule)
        .expect("Failed to write encrypted schedule to file");
}

/// replace "sender", "receiver" and "partner" in the email template text
fn get_mail_from_template(
    wichtel: &Member,
    partner: &Member,
    sender: &str,
    template: &str,
) -> String {
    debug!("{} -> {}", wichtel.first_name, partner.first_name);

    let mut text = template.to_string();
    text = text.replace("{{sender}}", &sender);
    text = text.replace("{{receiver}}", &wichtel.first_name);
    text = text.replace("{{partner}}", &partner.first_name);

    trace!("{}", text);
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
        if let Ok(password) = rpassword::prompt_password("Enter password: ") {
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

    let creds = Credentials::new(user_name, password);

    let mut transport = match config.security {
        Encryption::SslTls => SmtpTransport::relay(&config.server),
        Encryption::StartTls => SmtpTransport::starttls_relay(&config.server),
    }
    .unwrap();

    if let Some(port) = config.port {
        transport = transport.port(port);
    }

    transport
        .credentials(creds)
        .timeout(Some(Duration::from_secs(10)))
        .build()
}

/// Sends the mails to the members
fn send_mails(
    sender: &str,
    subject: &str,
    mails: Vec<(&Member, String)>,
    config: &Configuration,
    mut wait_time: f32,
    retries: u16,
) {
    let mailer = create_smtp_transporter(config);

    let sender_address = config
        .email
        .parse()
        .expect("Failed to parse sender email address");
    let sender_mailbox = Mailbox::new(Some(sender.to_string()), sender_address);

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

        let receiver_address = receiver.email.parse().expect(&format!(
            "Failed to parse receiver email address: {}",
            receiver.email
        ));
        let receiver_mailbox = Mailbox::new(Some(full_name.clone()), receiver_address);

        let email = Message::builder()
            .to(receiver_mailbox)
            .from(sender_mailbox.clone())
            .subject(subject)
            .body(text)
            .expect("Failed to create email");

        for i in 0..=retries {
            if i == 0 {
                print!("Sending mail to {}... ", full_name);
            } else {
                print!("Retrying sending mail to {} ({})...", full_name, i);
                wait_time += wait_time;
            }

            std::thread::sleep(std::time::Duration::from_secs_f32(wait_time));

            match mailer.send(&email) {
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
}

fn main() {
    env_logger::init();

    let args = CmdLineArgs::from_args();
    let config = load_config(&args.config);
    let participants = load_members(&args.participants);
    let template = load_template(&args.template);
    let seed = args.seed.unwrap_or_else(|| rand::thread_rng().gen());

    let key = args.key.map(|key| key.to_string());
    let previous_schedule = args
        .previous
        .map(|path| load_previous_schedule(&path, key.as_deref()));

    let mut wichtel_schedule =
        calculate_wichtel_schedule(&participants.members, seed, previous_schedule.as_ref());

    if let Some(ref filter) = args.filter {
        filter_wichtel_schedule(&mut wichtel_schedule, filter);
    }

    if let Some(output) = args.output.as_deref() {
        save_wichtel_schedule(&wichtel_schedule, output, &seed.to_string());
    }

    let mut mails = Vec::new();
    for (wichtel, partner) in wichtel_schedule {
        let mail = get_mail_from_template(wichtel, partner, &args.name, &template);
        mails.push((wichtel, mail));
    }

    if !args.test {
        send_mails(
            &args.name,
            &args.subject,
            mails,
            &config,
            args.wait,
            args.retries,
        );
    }
}

#[test]
fn test_schedule_calculation() {
    let participants = r#"{ "members": [
        { "firstName": "a", "lastName": "A", "family": "1", "email": "" },
        { "firstName": "b", "lastName": "B", "family": "2", "email": "" },
        { "firstName": "c", "lastName": "C", "family": "2", "email": "" },
        { "firstName": "d", "lastName": "D", "family": "3", "email": "" },
        { "firstName": "e", "lastName": "E", "family": "3", "email": "" },
        { "firstName": "f", "lastName": "F", "family": "3", "email": "" },
        { "firstName": "g", "lastName": "G", "family": "4", "email": "" },
        { "firstName": "h", "lastName": "H", "family": "4", "email": "" },
        { "firstName": "i", "lastName": "I", "family": "4", "email": "" },
        { "firstName": "j", "lastName": "J", "family": "4", "email": "" }
    ] }"#;
    let participants: Members = serde_json::from_str(participants).unwrap();
    let mut seed = rand::thread_rng().gen();
    let path = Path::new("test_schedule_calculation.dat");

    let schedule = calculate_wichtel_schedule(&participants.members, seed, None);
    save_wichtel_schedule(&schedule, path, &seed.to_string());

    for _ in 0..20 {
        let prev_schedule = load_previous_schedule(path, Some(&seed.to_string()));

        seed = rand::thread_rng().gen();

        let schedule =
            calculate_wichtel_schedule(&participants.members, seed, Some(&prev_schedule));

        for (wichtel, partner) in &schedule {
            if prev_schedule.contains(&((*wichtel).clone(), (*partner).clone())) {
                panic!("Invalid schedule");
            }
            if wichtel == partner || wichtel.family == partner.family {
                panic!("Invalid schedule");
            }
        }

        save_wichtel_schedule(&schedule, path, &seed.to_string());
    }

    std::fs::remove_file(path).unwrap();
}

use anyhow::Context;
use log::{debug, trace};
use rand::prelude::*;
use serde::Deserialize;
use std::fs::File;
use std::io::{prelude::*, BufReader};
use std::path::{Path, PathBuf};
use structopt::StructOpt;

use crate::mail::{Mail, SmtpConfiguration};
use crate::wichtel::{Assignment, Wichtel};

mod mail;
mod wichtel;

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

fn main() -> anyhow::Result<()> {
    env_logger::init();

    let args = CmdLineArgs::from_args();
    let config = File::open(args.config).context("Failed top open config file")?;
    let config = load_config(config)?;
    let participants =
        File::open(args.participants).context("Failed top open participants file")?;
    let participants = load_members(participants)?;
    let template = File::open(args.template).context("Failed to open template file")?;
    let template = load_template(template)?;
    let seed = args.seed.unwrap_or_else(|| rand::thread_rng().gen());

    let key = args.key.map(|key| key.to_string());

    let previous_schedule = if let Some(path) = args.previous {
        let schedule = File::open(path).context("Failed to open previous schedule file")?;
        Some(load_previous_schedule(schedule, key.as_deref())?)
    } else {
        None
    };

    let mut wichtel_schedule = crate::wichtel::calculate_wichtel_schedule(
        &participants,
        seed,
        previous_schedule.as_ref().map(|a| &a[..]),
    )?;

    if let Some(ref filter) = args.filter {
        crate::wichtel::filter_wichtel_schedule(&mut wichtel_schedule, filter);
    }

    if let Some(output) = args.output.as_deref() {
        save_wichtel_schedule(&wichtel_schedule, output, &seed.to_string())?;
    }

    let mut mails = Vec::new();
    for Assignment { wichtel, partner } in wichtel_schedule {
        let mail = get_mail_from_template(&wichtel, &partner, &args.name, &template);
        let mail = Mail {
            name: wichtel.first_name + " " + &wichtel.last_name,
            address: wichtel.email,
            text: mail,
        };
        mails.push(mail);
    }

    if !args.test {
        crate::mail::send_mails(
            &args.name,
            &args.subject,
            mails,
            &config,
            args.wait,
            args.retries,
        )?;
    }

    Ok(())
}

/// Load configuration from config.json
fn load_config(reader: impl Read) -> anyhow::Result<SmtpConfiguration> {
    serde_json::from_reader(BufReader::new(reader)).context("Failed to parse config")
}

/// Load member list from members.json
fn load_members(reader: impl Read) -> anyhow::Result<Vec<Wichtel>> {
    #[derive(Debug, Deserialize)]
    struct Members {
        members: Vec<Wichtel>,
    }

    let members: Members =
        serde_json::from_reader(BufReader::new(reader)).context("Failed to parse members")?;

    Ok(members.members)
}

/// Load email text template from template.txt
fn load_template(mut template: impl Read) -> anyhow::Result<String> {
    let mut buffer = String::new();
    template
        .read_to_string(&mut buffer)
        .context("Failed to load template")?;
    Ok(buffer)
}

/// replace "sender", "receiver" and "partner" in the email template text
fn get_mail_from_template(
    wichtel: &Wichtel,
    partner: &Wichtel,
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

/// Load wichtel schedule from a file
fn load_previous_schedule(
    mut reader: impl Read,
    key: Option<&str>,
) -> anyhow::Result<Vec<Assignment>> {
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .context("Failed to read encrypted schedule file")?;

    if let Some(key) = key {
        bytes = simplecrypt::decrypt(&bytes, key.as_bytes())
            .context("Failed to decrypt schedule file")?;
    }

    let text =
        String::from_utf8(bytes).context("Failed to read schedule file (not valid UTF-8)")?;
    serde_json::from_str(&text).context("Failed to deserialize previous schedule file")
}

/// Save wichtel schedule to a file
fn save_wichtel_schedule(schedule: &Vec<Assignment>, path: &Path, key: &str) -> anyhow::Result<()> {
    let text = serde_json::to_string(&schedule).context("Failed to serialize schedule")?;
    let encrypted_schedule = simplecrypt::encrypt(text.as_bytes(), key.as_bytes());

    let mut file =
        File::create(path).context(format!("Could not create {}", path.to_string_lossy()))?;

    file.write_all(&encrypted_schedule)
        .context("Failed to write encrypted schedule to file")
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
    ]}"#;
    let participants: Vec<Wichtel> = load_members(participants.as_bytes()).unwrap();
    let mut seed = rand::thread_rng().gen();
    let path = Path::new("test_schedule_calculation.dat");

    let schedule =
        crate::wichtel::calculate_wichtel_schedule(participants.as_slice(), seed, None).unwrap();
    save_wichtel_schedule(&schedule, path, &seed.to_string()).unwrap();

    for _ in 0..20 {
        let file = File::open(path).unwrap();
        let prev_schedule = load_previous_schedule(file, Some(&seed.to_string())).unwrap();

        seed = rand::thread_rng().gen();

        let schedule =
            crate::wichtel::calculate_wichtel_schedule(&participants, seed, Some(&prev_schedule))
                .unwrap();

        for assignment in &schedule {
            if prev_schedule.contains(assignment) {
                panic!("Invalid schedule");
            }
            if assignment.wichtel == assignment.partner
                || assignment.wichtel.family == assignment.partner.family
            {
                panic!("Invalid schedule");
            }
        }

        save_wichtel_schedule(&schedule, path, &seed.to_string()).unwrap();
    }

    std::fs::remove_file(path).unwrap();
}

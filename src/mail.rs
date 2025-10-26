use std::{io::Write, thread::sleep, time::Duration};

use anyhow::Context;
use lettre::{
    message::Mailbox,
    transport::smtp::{
        authentication::{Credentials, Mechanism, DEFAULT_MECHANISMS},
        client::{Tls, TlsParameters},
    },
    Message, SmtpTransport, Transport,
};
use reqwest::blocking::Client;
use schemars::JsonSchema;
use serde::Deserialize;

const fn default_smtp_port() -> u16 {
    587
}

/// SMTP configuration
#[derive(Deserialize, Debug, JsonSchema)]
pub struct SmtpConfiguration {
    /// user mail address
    email: String,
    /// SMTP server
    server: String,
    /// SMTP port
    #[serde(default = "default_smtp_port")]
    port: u16,
    /// SMTP username
    username: Option<String>,
    /// SMTP authentication
    authentication: SmtpAuthentication,
    /// SMTP encryption
    security: Encryption,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub enum Encryption {
    /// Establish SMTP communication with implicit SSL/TLS
    #[serde(rename = "SSL/TLS")]
    SslTls,
    /// Establish SMTP communication with STARTTLS
    #[serde(rename = "STARTTLS")]
    StartTls,
}

/// SMTP authentication method
#[derive(Deserialize, Debug, JsonSchema)]
pub enum SmtpAuthentication {
    /// Plain/basic SMTP authentication using username and password
    Plain(PlainAuthenticationConfiguration),
    /// Authentication based on an external OAuth2 provider
    OAuth2(OAuthProvider),
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct PlainAuthenticationConfiguration {
    /// SMTP password
    password: Option<String>,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct OAuthProvider {
    /// OAuth2 endpoint address for device codes
    pub device_code_endpoint: String,
    /// OAuth2 endpoint address for tokens
    pub token_endpoint: String,
    /// OAuth2 client ID
    pub client_id: String,
    /// OAuth2 token scope
    pub scope: String,
}

#[derive(Deserialize, Debug)]
#[allow(unused)]
struct DeviceCodeResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: Option<u64>,
    message: String,
}

#[derive(Deserialize, Debug)]
#[allow(unused)]
struct TokenResponse {
    access_token: String,
    token_type: String,
    expires_in: u64,
}

#[derive(Debug)]
pub struct Mail {
    pub name: String,
    pub address: String,
    pub text: String,
}

/// Sends the mails to the members
pub fn send_mails(
    sender: &str,
    subject: &str,
    mails: Vec<Mail>,
    config: &SmtpConfiguration,
    mut wait_time: f32,
    retries: u16,
) -> anyhow::Result<()> {
    let mailer = create_smtp_transporter(config)?;

    let sender_address = config
        .email
        .parse()
        .expect("Failed to parse sender email address");
    let sender_mailbox = Mailbox::new(Some(sender.to_string()), sender_address);

    for Mail {
        name,
        address,
        text,
    } in mails
    {
        if address.is_empty() {
            eprintln!("Warning: {name} is missing an email address - Skipped");
            continue;
        }

        let receiver_address = address
            .parse()
            .context(format!("Failed to parse email address: {address}"))?;
        let receiver_mailbox = Mailbox::new(Some(name.clone()), receiver_address);

        let email = Message::builder()
            .to(receiver_mailbox)
            .from(sender_mailbox.clone())
            .subject(subject)
            .body(text)
            .expect("Failed to create email");

        for i in 0..=retries {
            if i == 0 {
                print!("Sending mail to {name}... ");
            } else {
                print!("Retrying sending mail to {name} ({i})...");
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

    Ok(())
}

/// creates the configuration for the SMTP connection
fn create_smtp_transporter(config: &SmtpConfiguration) -> anyhow::Result<SmtpTransport> {
    let username = config
        .username
        .clone()
        .unwrap_or_else(|| request_input("username"));

    let (auth, creds) = match &config.authentication {
        SmtpAuthentication::Plain(config) => {
            let pw = config
                .password
                .clone()
                .unwrap_or_else(|| request_password());
            (DEFAULT_MECHANISMS.to_vec(), Credentials::new(username, pw))
        }
        SmtpAuthentication::OAuth2(config) => {
            let token = get_oauth_token(&config)?;
            (vec![Mechanism::Xoauth2], Credentials::new(username, token))
        }
    };

    let tls_params = TlsParameters::new(config.server.clone())?;
    let tls = match config.security {
        Encryption::SslTls => Tls::Wrapper(tls_params),
        Encryption::StartTls => Tls::Required(tls_params),
    };

    Ok(SmtpTransport::builder_dangerous(&config.server)
        .authentication(auth)
        .credentials(creds)
        .tls(tls)
        .port(config.port)
        .timeout(Some(Duration::from_secs(10)))
        .build())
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

/// Acquires an OAuth2 token from a OAuth provider
fn get_oauth_token(provider: &OAuthProvider) -> anyhow::Result<String> {
    let client = Client::new();

    let response = client
        .post(&provider.device_code_endpoint)
        .form(&[
            ("client_id", &provider.client_id),
            ("scope", &provider.scope),
        ])
        .send()?
        .json::<DeviceCodeResponse>()?;

    println!("{}", response.message);

    let response = loop {
        sleep(Duration::from_secs(response.interval.unwrap_or(2)));

        let response = client
            .post(&provider.token_endpoint)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", &provider.client_id),
                ("device_code", &response.device_code),
            ])
            .send()?;

        if response.status().is_success() {
            break response.json::<TokenResponse>()?;
        }

        let text = response.text()?;
        if !text.contains("authorization_pending") {
            anyhow::bail!("Token request failed: {text}");
        }
    };

    Ok(response.access_token)
}

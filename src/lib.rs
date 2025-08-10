use bon::Builder;
use lettre::{
    AsyncSmtpTransport, Message, Tokio1Executor,
    message::{
        MultiPart, SinglePart,
        header::{ContentTransferEncoding, ContentType},
    },
    transport::smtp::{PoolConfig, authentication::Credentials},
};
use serde::Deserialize;

pub use lettre::AsyncTransport;
pub type EmailMessage = Message;

#[cfg(test)]
use lettre::{address::Envelope, transport::stub::AsyncStubTransport};

#[derive(Builder)]
pub struct MailCannonLetter {
    #[builder(into)]
    from: String,
    #[builder(into)]
    to: Vec<String>,
    #[builder(into)]
    subject: String,
    #[builder(into)]
    html: String,
    #[builder(into)]
    text: String,
}

impl MailCannonLetter {
    pub fn to_message(self) -> Result<Message, MailCannonError> {
        let mut message = Message::builder()
            .from(self.from.parse()?)
            .subject(self.subject);

        for recipient in &self.to {
            message = message.to(recipient.parse()?);
        }

        Ok(message.multipart(
            MultiPart::alternative()
                .singlepart(
                    SinglePart::builder()
                        .header(ContentType::TEXT_PLAIN)
                        .header(ContentTransferEncoding::QuotedPrintable)
                        .body(self.text),
                )
                .singlepart(
                    SinglePart::builder()
                        .header(ContentType::TEXT_HTML)
                        .header(ContentTransferEncoding::QuotedPrintable)
                        .body(self.html),
                ),
        )?)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MailCannonError {
    #[error("email error: {0}")]
    Lettre(#[from] lettre::error::Error),
    #[error("address error: {0}")]
    Address(#[from] lettre::address::AddressError),
    #[error("smtp error: {0}")]
    Smtp(#[from] lettre::transport::smtp::Error),
    #[cfg(test)]
    #[error("stub error: {0}")]
    Stub(#[from] lettre::transport::stub::Error),
    #[error("no transport configured")]
    NoTransport,
}

// referencing https://gitlab.com/chomsky/mailer/-/blob/main/src/services/email_service.rs?ref_type=heads
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum TransportConfig {
    Smtp(SmtpConfig),
    #[cfg(test)]
    Test,
    #[default]
    None,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct MailCannonConfig {
    #[serde(default)]
    transport: TransportConfig,
    #[serde(default)]
    pub from: String,
}

impl MailCannonConfig {
    pub fn mailer(&self) -> Option<MailCannon> {
        match &self.transport {
            TransportConfig::Smtp(_) => Some(MailCannon::new(self.clone())),
            #[cfg(test)]
            TransportConfig::Test => Some(MailCannon::init_with_test_config()),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn test() -> Self {
        Self {
            transport: TransportConfig::Test,
            from: "test@example.com".to_string(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
}

#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub enum MailCannonTransport {
    Smtp(AsyncSmtpTransport<Tokio1Executor>),
    #[cfg(test)]
    Test(AsyncStubTransport),
    #[default]
    None,
}

impl MailCannonTransport {
    pub fn new(config: &MailCannonConfig) -> Self {
        match &config.transport {
            TransportConfig::Smtp(smtp_config) => {
                let credentials =
                    Credentials::new(smtp_config.username.clone(), smtp_config.password.clone());
                let pool_config = PoolConfig::default()
                    .max_size(10)
                    .idle_timeout(std::time::Duration::from_secs(30));

                let transport =
                    AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&smtp_config.host)
                        .expect("Failed to create transport")
                        .port(smtp_config.port)
                        .pool_config(pool_config)
                        .credentials(credentials)
                        .build();

                Self::Smtp(transport)
            }
            #[cfg(test)]
            TransportConfig::Test => Self::Test(AsyncStubTransport::new_ok()),
            _ => Self::None,
        }
    }

    #[cfg(test)]
    pub async fn messages(&self) -> Vec<(Envelope, String)> {
        match self {
            Self::Test(transport) => transport.messages().await,
            _ => unreachable!("this method is not implemented for non-test configurations"),
        }
    }

    pub async fn send(&self, message: Message) -> Result<(), MailCannonError> {
        match self {
            Self::Smtp(transport) => {
                transport.send(message).await?;
            }
            #[cfg(test)]
            Self::Test(transport) => {
                transport.send(message).await?;
            }
            Self::None => return Err(MailCannonError::NoTransport),
        };

        Ok(())
    }
}

#[derive(Clone, Debug, Default)]
pub struct MailCannon {
    pub config: MailCannonConfig,
    transport: MailCannonTransport,
}

impl MailCannon {
    pub fn new(config: MailCannonConfig) -> Self {
        let transport = MailCannonTransport::new(&config);

        Self { config, transport }
    }

    pub async fn send(&self, message: Message) -> Result<(), MailCannonError> {
        self.transport.send(message).await
    }

    #[cfg(test)]
    pub fn init_with_test_config() -> Self {
        Self::new(MailCannonConfig::test())
    }

    #[cfg(test)]
    pub async fn messages(&self) -> Vec<(Envelope, String)> {
        match &self.config.transport {
            TransportConfig::Test => self.transport.messages().await,
            _ => unreachable!("This method is not implemented for non-test configurations."),
        }
    }
}

impl From<MailCannonConfig> for MailCannon {
    fn from(config: MailCannonConfig) -> Self {
        Self::new(config)
    }
}

#[cfg(test)]
mod test_mail {
    use std::collections::HashMap;

    pub struct TestMail {
        pub contents: Vec<TestLetter>,
    }

    impl TestMail {
        pub async fn init(mail: super::MailCannon) -> Self {
            let mut contents = vec![];

            for (envelope, body) in mail.messages().await {
                let sender: String = envelope
                    .from()
                    .map(|address| address.to_string())
                    .unwrap_or_default();

                let recipients: Vec<String> = envelope
                    .to()
                    .iter()
                    .map(|recipient| recipient.to_string())
                    .collect();

                contents.push(TestLetter {
                    sender,
                    recipients,
                    body,
                });
            }

            Self { contents }
        }

        pub fn missing_content_for_recipient<Requirement: AsRef<str>>(
            &self,
            recipient: impl AsRef<str>,
            requirements: &[Requirement],
        ) -> MissingContent {
            let mut all_misses = vec![];
            let mut has_recipient = false;

            for letter in &self.contents {
                if !has_recipient && letter.has_recipient(&recipient) {
                    has_recipient = true;
                }

                let missing_content = letter.missing_content_summary(&recipient, requirements);

                if !missing_content.is_empty() {
                    all_misses.push(missing_content);
                }
            }

            MissingContent {
                has_letters: has_recipient,
                summaries: all_misses,
            }
        }
    }

    impl std::fmt::Display for TestMail {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            for letter in &self.contents {
                writeln!(formatter, "{letter}")?;
            }

            Ok(())
        }
    }

    pub struct TestLetter {
        pub sender: String,
        pub recipients: Vec<String>,
        pub body: String,
    }

    impl TestLetter {
        pub fn has_recipient(&self, recipient: impl AsRef<str>) -> bool {
            self.recipients.contains(&recipient.as_ref().to_string())
        }

        pub fn has_content(&self, content: impl AsRef<str>) -> bool {
            self.body.contains(&content.as_ref().to_string())
        }

        pub fn missing_content_summary<Content: AsRef<str>>(
            &self,
            recipient: impl AsRef<str>,
            contents: &[Content],
        ) -> MissingContentSummary {
            let mut missing = MissingContentSummary::default();

            if self.has_recipient(&recipient) {
                let mut misses = Vec::new();

                for content in contents {
                    if !self.has_content(content) {
                        misses.push(content.as_ref().to_string())
                    }
                }

                if !misses.is_empty() {
                    missing.insert(recipient.as_ref().to_string(), misses);
                }
            }

            missing
        }
    }

    #[derive(Default)]
    pub struct MissingContent {
        has_letters: bool,
        summaries: Vec<MissingContentSummary>,
    }

    impl MissingContent {
        pub fn no_letters(&self) -> bool {
            !self.has_letters
        }

        pub fn no_missing_content(&self) -> bool {
            let mut is_empty = true;

            for summary in &self.summaries {
                if !is_empty {
                    break;
                }

                if !summary.is_empty() {
                    is_empty = false;
                }
            }

            is_empty
        }

        pub fn summarize(&self) -> Result<String, std::fmt::Error> {
            use std::fmt::Write;

            let mut summary = String::new();

            for miss in &self.summaries {
                write!(&mut summary, "{}", miss.summarize()?)?
            }

            Ok(summary)
        }
    }

    impl std::fmt::Display for MissingContent {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(formatter, "{}", self.summarize()?)
        }
    }

    #[derive(Default)]
    pub struct MissingContentSummary {
        index: HashMap<String, Vec<String>>,
    }

    impl MissingContentSummary {
        fn insert(&mut self, recipient: String, misses: Vec<String>) {
            self.index.insert(recipient, misses);
        }

        pub fn is_empty(&self) -> bool {
            let mut is_empty = true;

            for misses in self.index.values() {
                if !is_empty {
                    break;
                }

                is_empty = misses.is_empty();
            }

            is_empty
        }

        pub fn summarize(&self) -> Result<String, std::fmt::Error> {
            use std::fmt::Write;

            let mut summary = String::new();

            for (recipient, misses) in &self.index {
                writeln!(&mut summary, "Letter to '{recipient}' is missing:")?;

                for item in misses {
                    writeln!(&mut summary, " - '{item}'")?
                }
            }

            Ok(summary)
        }
    }

    impl std::fmt::Debug for TestLetter {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter
                .debug_struct("TestEmail")
                .field("sender", &self.sender)
                .field("recipients", &self.recipients)
                .finish()
        }
    }

    impl std::fmt::Display for TestLetter {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            writeln!(formatter)?;
            writeln!(formatter, "---")?;

            for line in self.body.lines() {
                writeln!(formatter, "{line}")?;
            }

            Ok(())
        }
    }
}

#[cfg(test)]
pub use test_mail::*;

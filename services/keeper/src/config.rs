//! Configuration, read only from environment variables.

use std::fmt;

use uuid::Uuid;

const DEFAULT_PORT: u16 = 8080;

/// What the service needs to start.
#[derive(Clone)]
pub struct Config {
    /// Holds a password: never log it.
    pub database_url: String,
    pub port: u16,
    pub tenant_id: Uuid,
    pub audience: String,
    /// Lower-cased: Azure DevOps ignores case in organization names.
    pub organization_id: String,
}

/// Names the variable at fault, never its value.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("environment variable {0} is not set")]
    Missing(&'static str),
    #[error("environment variable {0} has an invalid value")]
    Invalid(&'static str),
}

impl Config {
    pub fn from_env() -> Result<Config, ConfigError> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// An empty value counts as not set.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Config, ConfigError> {
        let optional = |name: &str| lookup(name).filter(|value| !value.is_empty());
        let required = |name: &'static str| optional(name).ok_or(ConfigError::Missing(name));

        // Every required variable is read before any value is parsed.
        let database_url = required("DATABASE_URL")?;
        let tenant_id = required("ENTRA_TENANT_ID")?;
        let audience = required("ENTRA_AUDIENCE")?;
        let organization_id = required("AZDO_ORGANIZATION")?.trim().to_lowercase();
        if organization_id.is_empty() {
            return Err(ConfigError::Missing("AZDO_ORGANIZATION"));
        }

        let port = match optional("PORT") {
            Some(value) => value.parse().map_err(|_| ConfigError::Invalid("PORT"))?,
            None => DEFAULT_PORT,
        };
        let tenant_id = tenant_id
            .parse()
            .map_err(|_| ConfigError::Invalid("ENTRA_TENANT_ID"))?;

        Ok(Config {
            database_url,
            port,
            tenant_id,
            audience,
            organization_id,
        })
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("database_url", &format_args!("[redacted]"))
            .field("port", &self.port)
            .field("tenant_id", &self.tenant_id)
            .field("audience", &self.audience)
            .field("organization_id", &self.organization_id)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TENANT: &str = "6f9619ff-8b86-4d01-b42d-00cf4fc964ff";

    fn complete(key: &str) -> Option<String> {
        match key {
            "DATABASE_URL" => Some("postgres://keeper:hunter2@db.invalid/keeper".into()),
            "ENTRA_TENANT_ID" => Some(TENANT.into()),
            "ENTRA_AUDIENCE" => Some("api://keeper".into()),
            "AZDO_ORGANIZATION" => Some("contoso".into()),
            _ => None,
        }
    }

    #[test]
    fn missing_variable_is_named_without_values() {
        let err =
            Config::from_lookup(|k| (k != "ENTRA_TENANT_ID").then(|| "x".into())).unwrap_err();
        assert!(err.to_string().contains("ENTRA_TENANT_ID"));
    }

    #[test]
    fn empty_variable_counts_as_missing() {
        let err = Config::from_lookup(|k| {
            if k == "AZDO_ORGANIZATION" {
                Some(String::new())
            } else {
                complete(k)
            }
        })
        .unwrap_err();
        assert_eq!(err, ConfigError::Missing("AZDO_ORGANIZATION"));
    }

    #[test]
    fn organization_is_trimmed_and_lower_cased() {
        let with = |organization: &str| {
            Config::from_lookup(|k| match k {
                "AZDO_ORGANIZATION" => Some(organization.into()),
                _ => complete(k),
            })
        };
        assert_eq!(with(" Contoso\n").unwrap().organization_id, "contoso");
        assert_eq!(
            with(" \t").unwrap_err(),
            ConfigError::Missing("AZDO_ORGANIZATION")
        );
    }

    #[test]
    fn reads_every_variable_and_defaults_the_port() {
        let config = Config::from_lookup(complete).unwrap();
        assert_eq!(
            config.database_url,
            "postgres://keeper:hunter2@db.invalid/keeper"
        );
        assert_eq!(config.port, 8080);
        assert_eq!(config.tenant_id, TENANT.parse::<Uuid>().unwrap());
        assert_eq!(config.audience, "api://keeper");
        assert_eq!(config.organization_id, "contoso");
    }

    #[test]
    fn port_variable_overrides_the_default() {
        let config = Config::from_lookup(|k| {
            if k == "PORT" {
                Some("9000".into())
            } else {
                complete(k)
            }
        })
        .unwrap();
        assert_eq!(config.port, 9000);
    }

    #[test]
    fn invalid_value_is_named_without_the_value() {
        for name in ["PORT", "ENTRA_TENANT_ID"] {
            let err = Config::from_lookup(|k| {
                if k == name {
                    Some("secret-junk".into())
                } else {
                    complete(k)
                }
            })
            .unwrap_err();
            assert_eq!(err, ConfigError::Invalid(name));
            assert!(!err.to_string().contains("secret-junk"));
        }
    }

    #[test]
    fn debug_redacts_the_database_url() {
        let shown = format!("{:?}", Config::from_lookup(complete).unwrap());
        assert!(shown.contains("[redacted]"));
        assert!(!shown.contains("hunter2"));
        assert!(!shown.contains("db.invalid"));
    }
}

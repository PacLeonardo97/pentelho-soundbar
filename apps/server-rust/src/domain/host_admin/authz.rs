//! Deny-by-default authorization policy for Discord host administration commands.
//! Applies strictly to host-admin subcommands and NEVER restricts media commands.

use super::config::HostAdminConfig;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscordAuthzOutcome {
    Allowed,
    Disabled,
    MisconfiguredDenyByDefault,
    UserNotAllowed,
    MissingManageGuild,
}

impl DiscordAuthzOutcome {
    #[must_use]
    pub const fn is_allowed(&self) -> bool {
        matches!(self, Self::Allowed)
    }

    #[must_use]
    pub const fn user_message(&self) -> &'static str {
        match self {
            Self::Allowed => "",
            Self::Disabled => "A administração do host está desativada nesta instância.",
            Self::MisconfiguredDenyByDefault => {
                "Administração do host bloqueada por padrão: configure HOST_ADMIN_ALLOWED_USER_IDS."
            }
            Self::UserNotAllowed => {
                "Seu usuário não está na lista de operadores autorizados para administração do host."
            }
            Self::MissingManageGuild => {
                "Você precisa da permissão **Gerenciar Servidor** para executar este comando."
            }
        }
    }
}

/// Evaluates whether a Discord user may execute a host-admin command.
/// Denies by default when disabled or when `HOST_ADMIN_ALLOWED_USER_IDS` is empty.
#[must_use]
pub fn authorize_discord_admin(
    config: &HostAdminConfig,
    user_id: u64,
    has_manage_guild: bool,
    requires_manage_guild: bool,
) -> DiscordAuthzOutcome {
    if !config.enabled {
        return DiscordAuthzOutcome::Disabled;
    }
    if config.allowed_user_ids.is_empty() {
        return DiscordAuthzOutcome::MisconfiguredDenyByDefault;
    }
    if !config.allowed_user_ids.contains(&user_id) {
        return DiscordAuthzOutcome::UserNotAllowed;
    }
    if requires_manage_guild && !has_manage_guild {
        return DiscordAuthzOutcome::MissingManageGuild;
    }
    DiscordAuthzOutcome::Allowed
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn configured() -> HostAdminConfig {
        HostAdminConfig {
            enabled: true,
            running_in_docker: true,
            allowed_user_ids: HashSet::from([222_222_222_222_222_222]),
            ..HostAdminConfig::default()
        }
    }

    #[test]
    fn denies_when_disabled_or_missing_user_allowlist_and_allows_outside_docker() {
        let disabled = HostAdminConfig::default();
        assert_eq!(
            authorize_discord_admin(&disabled, 2, true, false),
            DiscordAuthzOutcome::Disabled
        );

        let outside_docker = HostAdminConfig {
            running_in_docker: false,
            ..configured()
        };
        assert_eq!(
            authorize_discord_admin(&outside_docker, 222_222_222_222_222_222, true, true),
            DiscordAuthzOutcome::Allowed
        );

        let no_allowlists = HostAdminConfig {
            enabled: true,
            running_in_docker: true,
            ..HostAdminConfig::default()
        };
        assert_eq!(
            authorize_discord_admin(&no_allowlists, 2, true, false),
            DiscordAuthzOutcome::MisconfiguredDenyByDefault
        );
    }

    #[test]
    fn enforces_user_allowlist_and_manage_guild() {
        let cfg = configured();
        assert_eq!(
            authorize_discord_admin(&cfg, 999, true, false),
            DiscordAuthzOutcome::UserNotAllowed
        );
        assert_eq!(
            authorize_discord_admin(&cfg, 222_222_222_222_222_222, false, true),
            DiscordAuthzOutcome::MissingManageGuild
        );
        assert_eq!(
            authorize_discord_admin(&cfg, 222_222_222_222_222_222, false, false),
            DiscordAuthzOutcome::Allowed
        );
        assert_eq!(
            authorize_discord_admin(&cfg, 222_222_222_222_222_222, true, true),
            DiscordAuthzOutcome::Allowed
        );
    }
}

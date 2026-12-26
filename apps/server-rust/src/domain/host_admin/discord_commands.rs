//! Discord host administration commands integrated under the existing bot command prefix
//! (`settings.application().prefix`) plus the 20-second interactive Accept/Decline button handler.

use std::collections::BTreeMap;

use serenity::builder::{
    CreateActionRow, CreateAllowedMentions, CreateButton, CreateEmbed, CreateEmbedFooter,
    CreateInteractionResponse, CreateInteractionResponseMessage, CreateMessage, EditMessage,
};
use serenity::model::application::{ButtonStyle, ComponentInteraction};
use serenity::model::channel::Message;
use serenity::model::permissions::Permissions;
use serenity::model::timestamp::Timestamp;
use serenity::prelude::Context;

use crate::app::AppState;
use crate::host_agent::contracts::{
    ContainerAction, DEFAULT_LOG_TAIL_LINES, HostStatusResponse, MetricScope,
};
use crate::host_agent::system::format_kib_gib;

use super::authz::authorize_discord_admin;
use super::confirmation::{CONFIRMATION_TTL, ConfirmationDecision, parse_docker_button_id};
use super::dns::{CloudflareDnsRecord, DnsSyncResultKind, validate_n8n_webhook_config};

const EMBED_COLOR: u32 = 0x008b_5cf6;
const COLOR_SUCCESS: u32 = 0x0022_c55e;
const COLOR_WARNING: u32 = 0x00f5_9e0b;
const COLOR_ERROR: u32 = 0x00ef_4444;

/// Metadata for each host administration command sharing the existing bot prefix.
#[derive(Debug, Clone, Copy)]
pub struct HostCommandSpec {
    pub name: &'static str,
    pub category: &'static str,
    pub usage: Option<&'static str>,
    pub description: &'static str,
    pub requires_manage_guild: bool,
}

pub const HOST_COMMANDS: &[HostCommandSpec] = &[
    HostCommandSpec {
        name: "dashboard",
        category: "system",
        usage: None,
        description: "Painel consolidado do servidor",
        requires_manage_guild: false,
    },
    HostCommandSpec {
        name: "status",
        category: "system",
        usage: None,
        description: "Mostra CPU, RAM, temperatura, uptime e Docker do servidor",
        requires_manage_guild: false,
    },
    HostCommandSpec {
        name: "disk",
        category: "system",
        usage: None,
        description: "Uso de discos e partições",
        requires_manage_guild: false,
    },
    HostCommandSpec {
        name: "network",
        category: "system",
        usage: None,
        description: "Mostra interfaces de rede e gateway",
        requires_manage_guild: false,
    },
    HostCommandSpec {
        name: "dns",
        category: "system",
        usage: None,
        description: "Consulta registros DNS diretamente na Cloudflare.",
        requires_manage_guild: false,
    },
    HostCommandSpec {
        name: "dns-sync",
        category: "system",
        usage: None,
        description: "Executa a sincronização DNS no n8n e aguarda o resultado final",
        requires_manage_guild: true,
    },
    HostCommandSpec {
        name: "containers",
        category: "docker",
        usage: None,
        description: "Lista os containers Docker (somente em container Docker)",
        requires_manage_guild: false,
    },
    HostCommandSpec {
        name: "logs",
        category: "docker",
        usage: Some("<container>"),
        description: "Mostra os últimos logs de um container permitido",
        requires_manage_guild: true,
    },
    HostCommandSpec {
        name: "start",
        category: "docker",
        usage: Some("<container>"),
        description: "Inicia um container permitido",
        requires_manage_guild: true,
    },
    HostCommandSpec {
        name: "stop",
        category: "docker",
        usage: Some("<container>"),
        description: "Para um container permitido (sem argumento para a música)",
        requires_manage_guild: true,
    },
    HostCommandSpec {
        name: "restart",
        category: "docker",
        usage: Some("<container>"),
        description: "Reinicia um container permitido",
        requires_manage_guild: true,
    },
];

/// Parses a host-admin command under the existing bot prefix.
/// Returns `None` for any media/soundboard command (including `stop` without container argument).
#[must_use]
pub fn parse_host_admin_command<'a>(
    content: &'a str,
    prefix: &str,
) -> Option<(String, Vec<&'a str>)> {
    let trimmed = content.trim();
    let lower_trimmed = trimmed.to_ascii_lowercase();
    let lower_prefix = prefix.trim().to_ascii_lowercase();
    if lower_prefix.is_empty() || !lower_trimmed.starts_with(&format!("{lower_prefix} ")) {
        return None;
    }
    let rest = trimmed[lower_prefix.len()..].trim();
    let mut parts = rest.split_whitespace();
    let name = parts.next()?.to_ascii_lowercase();
    let args: Vec<&'a str> = parts.collect();

    // Preserve `<prefix> stop` (no args) for media playback stop.
    if name == "stop" && args.is_empty() {
        return None;
    }
    if HOST_COMMANDS.iter().any(|spec| spec.name == name) {
        Some((name, args))
    } else {
        None
    }
}

fn no_mentions() -> CreateAllowedMentions {
    CreateAllowedMentions::new()
        .empty_users()
        .empty_roles()
        .replied_user(false)
}

async fn reply_text(ctx: &Context, msg: &Message, text: impl Into<String>) {
    let builder = CreateMessage::new()
        .content(text)
        .reference_message(msg)
        .allowed_mentions(no_mentions());
    let _ = msg.channel_id.send_message(&ctx.http, builder).await;
}

async fn reply_embeds(ctx: &Context, msg: &Message, embeds: Vec<CreateEmbed>) {
    let builder = CreateMessage::new()
        .embeds(embeds)
        .reference_message(msg)
        .allowed_mentions(no_mentions());
    let _ = msg.channel_id.send_message(&ctx.http, builder).await;
}

fn safe_text(value: &str, max_len: usize) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(ch, '`' | '*' | '_' | '~' | '|' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.chars().take(max_len).collect()
}

fn fenced_block(text: &str) -> String {
    let safe = text.replace("```", "[removed] ");
    format!("```text\n{safe}\n```")
}

async fn member_has_manage_guild(ctx: &Context, msg: &Message) -> bool {
    let Some(guild_id) = msg.guild_id else {
        return false;
    };
    if let Some(guild) = ctx.cache.guild(guild_id)
        && let Some(member) = guild.members.get(&msg.author.id)
    {
        #[allow(deprecated)]
        let perms = guild.member_permissions(member);
        return perms.contains(Permissions::MANAGE_GUILD)
            || perms.contains(Permissions::ADMINISTRATOR);
    }
    if let Ok(member) = guild_id.member(&ctx.http, msg.author.id).await
        && let Ok(roles) = guild_id.roles(&ctx.http).await
    {
        for role_id in &member.roles {
            if let Some(role) = roles.get(role_id)
                && (role.permissions.contains(Permissions::MANAGE_GUILD)
                    || role.permissions.contains(Permissions::ADMINISTRATOR))
            {
                return true;
            }
        }
    }
    false
}

/// Attempts to handle a Discord message as a host-admin command using the existing bot prefix.
/// Returns `true` if the message matched a known host-admin command; returns `false` for all
/// media/soundboard commands so they continue to the regular chat handler untouched.
pub async fn try_handle_discord_host_command(
    ctx: &Context,
    msg: &Message,
    state: &AppState,
) -> bool {
    let prefix = state.settings.application().prefix;
    let Some((cmd_name, args)) = parse_host_admin_command(&msg.content, &prefix) else {
        return false;
    };

    if msg.guild_id.is_none() {
        return true;
    }

    let Some(spec) = HOST_COMMANDS.iter().find(|spec| spec.name == cmd_name) else {
        return false;
    };

    let has_manage = if spec.requires_manage_guild {
        member_has_manage_guild(ctx, msg).await
    } else {
        false
    };
    let authz = authorize_discord_admin(
        &state.host_admin.config,
        msg.author.id.get(),
        has_manage,
        spec.requires_manage_guild,
    );
    if !authz.is_allowed() {
        reply_text(ctx, msg, authz.user_message()).await;
        return true;
    }

    match spec.name {
        "status" => cmd_status(ctx, msg, state).await,
        "dashboard" => cmd_dashboard(ctx, msg, state).await,
        "network" => cmd_network(ctx, msg, state).await,
        "disk" => cmd_disk(ctx, msg, state).await,
        "containers" => cmd_containers(ctx, msg, state).await,
        "logs" => cmd_logs(ctx, msg, state, &args, &prefix).await,
        "start" => cmd_control(ctx, msg, state, &args, &prefix, ContainerAction::Start).await,
        "stop" => cmd_control(ctx, msg, state, &args, &prefix, ContainerAction::Stop).await,
        "restart" => cmd_control(ctx, msg, state, &args, &prefix, ContainerAction::Restart).await,
        "dns" => cmd_dns(ctx, msg, state).await,
        "dns-sync" => cmd_dns_sync(ctx, msg, state).await,
        _ => {}
    }
    true
}

/// Sends a rich categorized Discord Embed listing all active bot commands (audio, soundboard,
/// Discord voice, custom triggers, and host/Docker administration when enabled), following the
/// exact structure of `discord-controller-raspberry`'s `Central de Comandos`.
#[allow(clippy::too_many_lines)]
pub async fn send_discord_help_embed(ctx: &Context, msg: &Message, state: &AppState, prefix: &str) {
    let audio_entries = [
        (
            "play <som ou música>",
            "Reproduz um som cadastrado ou busca música",
        ),
        ("stop", "Interrompe a reprodução atual"),
        ("pause", "Pausa a reprodução"),
        ("resume", "Retoma a reprodução"),
        ("skip", "Pula para o próximo item da fila"),
        ("previous", "Reproduz o áudio anterior"),
        ("shuffle", "Embaralha a fila"),
        ("repeat", "Alterna o modo de repetição"),
        ("seek <segundos>", "Avança para uma posição"),
        ("volume <0-100>", "Ajusta o volume do Discord"),
        ("queue", "Mostra a fila de reprodução"),
        ("clearqueue", "Limpa a fila"),
        ("nowplaying", "Mostra o que está tocando agora"),
    ];
    let voice_entries = [
        ("sons", "Lista os sons cadastrados no soundboard"),
        ("join", "Entra no seu canal de voz (alias: `entrar`)"),
        ("leave", "Sai do canal de voz (alias: `sair`)"),
    ];

    let mut embed = CreateEmbed::new()
        .color(EMBED_COLOR)
        .title("Central de Comandos")
        .description(format!(
            "Gerencie áudio, soundboard e o servidor. Prefixo: `{prefix}`"
        ));

    let mut total_commands = audio_entries.len() + voice_entries.len() + 1;
    let mut categories = 0usize;

    let audio_value = format!(
        "*Controle de reprodução e fila no Discord.*\n{}",
        audio_entries
            .iter()
            .map(|(usage, desc)| format!("`{prefix} {usage}` — {desc}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    embed = embed.field("🎵 MÚSICA & ÁUDIO", audio_value, false);
    categories += 1;

    let voice_value = format!(
        "*Canal de voz e biblioteca de sons.*\n{}",
        voice_entries
            .iter()
            .map(|(usage, desc)| format!("`{prefix} {usage}` — {desc}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    embed = embed.field("🔊 SOUNDBOARD & VOZ", voice_value, false);
    categories += 1;

    let repo = crate::infrastructure::repositories::soundboard::SoundboardRepository::new(
        state.db.clone(),
    );
    let custom: Vec<(String, String)> = repo
        .list_commands()
        .unwrap_or_default()
        .into_iter()
        .filter(|c| c.enabled != 0)
        .map(|c| (c.trigger, c.name))
        .collect();
    if !custom.is_empty() {
        total_commands += custom.len();
        let mut lines = vec!["*Atalhos de sons personalizados.*".to_owned()];
        let mut len = lines[0].len();
        for (trigger, name) in &custom {
            let line = format!("`{prefix} {trigger}` — {}", safe_text(name, 60));
            if len + line.len() + 1 > 980 {
                lines.push("… e outros comandos cadastrados.".to_owned());
                break;
            }
            len += line.len() + 1;
            lines.push(line);
        }
        embed = embed.field("✨ PERSONALIZADOS", lines.join("\n"), false);
        categories += 1;
    }

    if state.host_admin.is_enabled() {
        let host_sections = [
            ("system", "🖥️ SISTEMA", "Recursos, rede, disco e DNS."),
            ("docker", "🐳 DOCKER", "Containers Docker no servidor."),
        ];
        for (id, title, desc) in host_sections {
            let entries: Vec<String> = HOST_COMMANDS
                .iter()
                .filter(|c| c.category == id)
                .map(|c| {
                    let usage = c.usage.map_or(String::new(), |u| format!(" {u}"));
                    format!("`{prefix} {}{usage}` — {}", c.name, c.description)
                })
                .collect();
            if entries.is_empty() {
                continue;
            }
            total_commands += entries.len();
            categories += 1;
            embed = embed.field(title, format!("*{desc}*\n{}", entries.join("\n")), false);
        }
    }

    embed = embed
        .field(
            "⚙️ GERAL",
            format!("*Ajuda do bot.*\n`{prefix} help` — Lista comandos por domínio"),
            false,
        )
        .footer(CreateEmbedFooter::new(format!(
            "{total_commands} comandos • {} categorias",
            categories + 1
        )));

    reply_embeds(ctx, msg, vec![embed]).await;
}

/// Sends a Discord reply embed for standard chat command responses (`sons`, `queue`, `join`, etc.),
/// disabling mentions and replying cleanly to the invoking message.
pub async fn reply_command_embed(
    ctx: &Context,
    msg: &Message,
    title: &str,
    description: &str,
    is_error: bool,
) {
    let embed = CreateEmbed::new()
        .color(if is_error { COLOR_ERROR } else { EMBED_COLOR })
        .title(title)
        .description(description.chars().take(3900).collect::<String>());
    reply_embeds(ctx, msg, vec![embed]).await;
}

fn status_summary_lines(status: &HostStatusResponse) -> String {
    format!(
        "**CPU:** {}\n**RAM (inclui cache):** {}\n**Temperatura:** {}\n**Uptime:** {}",
        status.cpu_display,
        status.memory_display,
        status.temperature_display,
        status.uptime_display
    )
}

async fn cmd_status(ctx: &Context, msg: &Message, state: &AppState) {
    match state.host_admin.status().await {
        Ok(status) => {
            let docker_val = if status.docker_available {
                format!("{} ativos", status.containers_running)
            } else {
                status.containers_summary
            };
            let scope_note = match status.scope {
                MetricScope::Host => "Fonte: host local.",
                MetricScope::Container => "Fonte: container Docker do SoundBot.",
                MetricScope::Unknown => "Fonte de métricas não determinada.",
            };
            let embed = CreateEmbed::new()
                .color(EMBED_COLOR)
                .title("Servidor — Status")
                .field("CPU", status.cpu_display, true)
                .field("RAM (inclui cache)", status.memory_display, true)
                .field("Temperatura", status.temperature_display, true)
                .field("Uptime", status.uptime_display, true)
                .field("Docker", docker_val, true)
                .footer(CreateEmbedFooter::new(scope_note))
                .timestamp(Timestamp::now());
            reply_embeds(ctx, msg, vec![embed]).await;
        }
        Err(err) => reply_text(ctx, msg, err).await,
    }
}

async fn cmd_dashboard(ctx: &Context, msg: &Message, state: &AppState) {
    let (status_res, disk_res, net_res) = tokio::join!(
        state.host_admin.status(),
        state.host_admin.disk(Some("/")),
        state.host_admin.network(),
    );

    let status = match status_res {
        Ok(s) => s,
        Err(err) => {
            reply_text(ctx, msg, err).await;
            return;
        }
    };

    let disk_text = disk_res
        .ok()
        .and_then(|d| d.entries.into_iter().next())
        .map_or_else(
            || "N/D".to_owned(),
            |entry| {
                format!(
                    "{} usado ({} / {} GiB)",
                    entry.percent,
                    format_kib_gib(entry.used_kib),
                    format_kib_gib(entry.total_kib)
                )
            },
        );

    let net_text = match net_res {
        Ok(net) => format!(
            "**Host:** {}\n{}\n**Gateway IPv4:** {}",
            safe_text(&net.hostname, 80),
            format_network_addresses(&net.addresses, 360),
            safe_text(&net.gateway, 80)
        ),
        Err(_) => "Indisponível".to_owned(),
    };

    let embed = CreateEmbed::new()
        .color(EMBED_COLOR)
        .title("Servidor — Dashboard")
        .description("Visão geral do sistema.")
        .field("🖥️ Sistema", status_summary_lines(&status), false)
        .field("💾 Disco /", disk_text, false)
        .field("🐳 Docker", status.containers_summary, false)
        .field(
            "🌐 Rede",
            net_text.chars().take(1000).collect::<String>(),
            false,
        )
        .footer(CreateEmbedFooter::new(
            "Métricas de rede e disco podem refletir o container Docker.",
        ))
        .timestamp(Timestamp::now());
    reply_embeds(ctx, msg, vec![embed]).await;
}

fn format_network_addresses(
    addresses: &[crate::host_agent::contracts::NetworkAddressEntry],
    max_family_len: usize,
) -> String {
    ["IPv4", "IPv6"]
        .into_iter()
        .map(|family| {
            let mut lines = Vec::new();
            let mut total_len = 0usize;
            for item in addresses.iter().filter(|a| a.family == family) {
                let line = format!("{}: `{}`", safe_text(&item.name, 40), item.address);
                if total_len + line.len() + 1 > max_family_len.saturating_sub(2) {
                    lines.push("…".to_owned());
                    break;
                }
                total_len += line.len() + 1;
                lines.push(line);
            }
            let body = if lines.is_empty() {
                "Nenhum endereço encontrado.".to_owned()
            } else {
                lines.join("\n")
            };
            format!("**{family}**\n{body}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

async fn cmd_network(ctx: &Context, msg: &Message, state: &AppState) {
    match state.host_admin.network().await {
        Ok(net) => {
            let footer = match net.scope {
                MetricScope::Host => "Interfaces e gateway do host.",
                _ => "Em Docker sem network_mode host, interfaces podem refletir o container.",
            };
            let embed = CreateEmbed::new()
                .color(EMBED_COLOR)
                .title("Rede — Servidor")
                .description(format_network_addresses(&net.addresses, 1700))
                .field("Gateway IPv4 padrão", net.gateway, false)
                .footer(CreateEmbedFooter::new(footer));
            reply_embeds(ctx, msg, vec![embed]).await;
        }
        Err(err) => reply_text(ctx, msg, err).await,
    }
}

async fn cmd_disk(ctx: &Context, msg: &Message, state: &AppState) {
    match state.host_admin.disk(None).await {
        Ok(disk) => {
            let content = disk
                .entries
                .into_iter()
                .take(20)
                .map(|entry| {
                    format!(
                        "**{}** — {} usado\n{} / {} GiB • `{}`",
                        entry.mount,
                        entry.percent,
                        format_kib_gib(entry.used_kib),
                        format_kib_gib(entry.total_kib),
                        entry.filesystem
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            let desc = if content.is_empty() {
                "Nenhum disco encontrado.".to_owned()
            } else {
                content.chars().take(3900).collect()
            };
            let embed = CreateEmbed::new()
                .color(EMBED_COLOR)
                .title("Discos e partições")
                .description(desc)
                .footer(CreateEmbedFooter::new(
                    "Em Docker, df pode mostrar montagens do container, não todos os discos do host.",
                ));
            reply_embeds(ctx, msg, vec![embed]).await;
        }
        Err(err) => reply_text(ctx, msg, err).await,
    }
}

async fn cmd_containers(ctx: &Context, msg: &Message, state: &AppState) {
    match state.host_admin.containers().await {
        Ok(info) if info.available => {
            let desc = if info.entries.is_empty() {
                "Nenhum container encontrado.".to_owned()
            } else {
                info.entries
                    .iter()
                    .map(|c| format!("**{}** — {}", c.name, c.status))
                    .collect::<Vec<_>>()
                    .join("\n")
                    .chars()
                    .take(3900)
                    .collect()
            };
            let embed = CreateEmbed::new()
                .color(EMBED_COLOR)
                .title(format!("Containers ({})", info.total))
                .description(desc);
            reply_embeds(ctx, msg, vec![embed]).await;
        }
        Ok(_) => reply_text(ctx, msg, "Docker indisponível neste container.").await,
        Err(err) => reply_text(ctx, msg, err).await,
    }
}

async fn cmd_logs(ctx: &Context, msg: &Message, state: &AppState, args: &[&str], prefix: &str) {
    if let Err(err) = state.host_admin.ensure_docker_runtime() {
        reply_text(ctx, msg, err).await;
        return;
    }
    let Some(name) = args.first().copied() else {
        reply_text(
            ctx,
            msg,
            format!("Container não permitido ou não informado. Uso: `{prefix} logs <container>`"),
        )
        .await;
        return;
    };
    if !state.host_admin.config.is_container_allowed(name) {
        reply_text(
            ctx,
            msg,
            format!("Container não permitido ou não informado. Uso: `{prefix} logs <container>`"),
        )
        .await;
        return;
    }
    match state
        .host_admin
        .container_logs(name, DEFAULT_LOG_TAIL_LINES)
        .await
    {
        Ok(resp) => {
            let clipped = if resp.logs.len() > 1750 {
                let mut start = resp.logs.len() - 1750;
                while start < resp.logs.len() && !resp.logs.is_char_boundary(start) {
                    start += 1;
                }
                &resp.logs[start..]
            } else {
                resp.logs.as_str()
            };
            reply_text(
                ctx,
                msg,
                format!(
                    "Logs de **{}** (últimas {} linhas):\n{}",
                    resp.container,
                    resp.tail,
                    fenced_block(clipped)
                ),
            )
            .await;
        }
        Err(err) => reply_text(ctx, msg, err).await,
    }
}

fn confirmation_buttons(request_id: &str, disabled: bool) -> CreateActionRow {
    CreateActionRow::Buttons(vec![
        CreateButton::new(format!("docker:{request_id}:accept"))
            .label("Aceitar")
            .style(ButtonStyle::Success)
            .disabled(disabled),
        CreateButton::new(format!("docker:{request_id}:decline"))
            .label("Recusar")
            .style(ButtonStyle::Danger)
            .disabled(disabled),
    ])
}

async fn cmd_control(
    ctx: &Context,
    msg: &Message,
    state: &AppState,
    args: &[&str],
    prefix: &str,
    action: ContainerAction,
) {
    if let Err(err) = state.host_admin.ensure_docker_runtime() {
        reply_text(ctx, msg, err).await;
        return;
    }
    let Some(name) = args.first().copied() else {
        reply_text(
            ctx,
            msg,
            format!(
                "Container não permitido ou não informado. Uso: `{prefix} {} <container>`",
                action.as_str()
            ),
        )
        .await;
        return;
    };
    if !state.host_admin.config.is_container_allowed(name) {
        reply_text(
            ctx,
            msg,
            format!(
                "Container não permitido ou não informado. Uso: `{prefix} {} <container>`",
                action.as_str()
            ),
        )
        .await;
        return;
    }
    let Some(guild_id) = msg.guild_id else {
        return;
    };

    let pending = state.host_admin.confirmations.create(
        action,
        name.to_owned(),
        msg.author.id.get(),
        guild_id.get(),
    );
    let request_id = pending.request_id.clone();

    let builder = CreateMessage::new()
        .content(format!(
            "Confirma `{}` no container **{}**? Escolha uma opção em até 20 segundos.",
            action.as_str(),
            name
        ))
        .components(vec![confirmation_buttons(&request_id, false)])
        .reference_message(msg)
        .allowed_mentions(no_mentions());

    let Ok(mut sent) = msg.channel_id.send_message(&ctx.http, builder).await else {
        return;
    };

    let http = ctx.http.clone();
    let confirmations = state.host_admin.confirmations.clone();
    tokio::spawn(async move {
        tokio::time::sleep(CONFIRMATION_TTL).await;
        if confirmations.expire_if_pending(&request_id) {
            let edit = EditMessage::new()
                .content("Operação cancelada: o prazo de confirmação expirou ou a confirmação ficou indisponível.")
                .components(vec![confirmation_buttons(&request_id, true)])
                .allowed_mentions(no_mentions());
            let _ = sent.edit(&http, edit).await;
        }
    });
}

/// Handles `docker:<requestId>:accept|decline` button interactions with requester-only check,
/// 20-second TTL, permission & allowlist revalidation at acceptance time, and single execution.
#[allow(clippy::too_many_lines)]
pub async fn handle_component_interaction(
    ctx: &Context,
    interaction: &ComponentInteraction,
    state: &AppState,
) {
    let Some((request_id, accept)) = parse_docker_button_id(&interaction.data.custom_id) else {
        return;
    };
    let decision =
        state
            .host_admin
            .confirmations
            .decide(request_id, interaction.user.id.get(), accept);

    match decision {
        ConfirmationDecision::WrongUser => {
            let _ = interaction
                .create_response(
                    &ctx.http,
                    CreateInteractionResponse::Message(
                        CreateInteractionResponseMessage::new()
                            .content("Somente quem solicitou a operação pode aceitar ou recusar.")
                            .ephemeral(true),
                    ),
                )
                .await;
        }
        ConfirmationDecision::Expired | ConfirmationDecision::NotFound => {
            let _ = interaction
                .create_response(
                    &ctx.http,
                    CreateInteractionResponse::UpdateMessage(
                        CreateInteractionResponseMessage::new()
                            .content("Operação cancelada: o prazo de confirmação expirou ou a confirmação ficou indisponível.")
                            .components(vec![confirmation_buttons(request_id, true)])
                            .allowed_mentions(no_mentions()),
                    ),
                )
                .await;
        }
        ConfirmationDecision::AlreadyConsumed => {
            let _ = interaction
                .create_response(
                    &ctx.http,
                    CreateInteractionResponse::Message(
                        CreateInteractionResponseMessage::new()
                            .content("Esta confirmação já foi processada.")
                            .ephemeral(true),
                    ),
                )
                .await;
        }
        ConfirmationDecision::Declined { action, container } => {
            let _ = interaction
                .create_response(
                    &ctx.http,
                    CreateInteractionResponse::UpdateMessage(
                        CreateInteractionResponseMessage::new()
                            .content(format!(
                                "Operação `{}` recusada. Nenhuma alteração foi feita em **{}**.",
                                action.as_str(),
                                container
                            ))
                            .components(vec![confirmation_buttons(request_id, true)])
                            .allowed_mentions(no_mentions()),
                    ),
                )
                .await;
        }
        ConfirmationDecision::Accepted {
            request_id: req_id,
            action,
            container,
            guild_id,
        } => {
            let has_manage = interaction
                .member
                .as_ref()
                .and_then(|m| m.permissions)
                .is_some_and(|p| {
                    p.contains(Permissions::MANAGE_GUILD) || p.contains(Permissions::ADMINISTRATOR)
                });
            let authz = authorize_discord_admin(
                &state.host_admin.config,
                interaction.user.id.get(),
                has_manage,
                true,
            );
            if !authz.is_allowed() || !state.host_admin.config.is_container_allowed(&container) {
                let _ = interaction
                    .create_response(
                        &ctx.http,
                        CreateInteractionResponse::UpdateMessage(
                            CreateInteractionResponseMessage::new()
                                .content("Operação cancelada: permissão insuficiente ou container não autorizado.")
                                .components(vec![confirmation_buttons(&req_id, true)])
                                .allowed_mentions(no_mentions()),
                        ),
                    )
                    .await;
                return;
            }

            let _ = interaction
                .create_response(
                    &ctx.http,
                    CreateInteractionResponse::UpdateMessage(
                        CreateInteractionResponseMessage::new()
                            .content(format!(
                                "Executando `{}` em **{}**...",
                                action.as_str(),
                                container
                            ))
                            .components(vec![confirmation_buttons(&req_id, true)])
                            .allowed_mentions(no_mentions()),
                    ),
                )
                .await;

            let actor = interaction.user.id.get().to_string();
            let guild_str = guild_id.to_string();
            let result_text = match state
                .host_admin
                .control_container(
                    &container,
                    action,
                    &actor,
                    "discord",
                    Some(&guild_str),
                    req_id.clone(),
                )
                .await
            {
                Ok(resp) => resp.message,
                Err(err) => err,
            };

            let mut msg = interaction.message.clone();
            let _ = msg
                .edit(
                    &ctx.http,
                    EditMessage::new()
                        .content(result_text)
                        .components(vec![confirmation_buttons(&req_id, true)])
                        .allowed_mentions(no_mentions()),
                )
                .await;
        }
    }
}

fn format_dns_record(record: &CloudflareDnsRecord) -> String {
    let proxy = if record.proxiable == Some(true) {
        Some(if record.proxied == Some(true) {
            "🟠 Proxied"
        } else {
            "⚪ DNS Only"
        })
    } else {
        None
    };
    let ttl = if record.ttl == 1 {
        "Auto".to_owned()
    } else {
        format!("{}s", record.ttl)
    };
    let mut meta = Vec::new();
    if let Some(p) = proxy {
        meta.push(p.to_owned());
    }
    meta.push(format!("TTL: {ttl}"));
    if let Some(prio) = record.priority {
        meta.push(format!("Prioridade: {prio}"));
    }
    format!(
        "**{}**\n`{}`\n{}",
        record.name,
        record.content,
        meta.join(" • ")
    )
}

async fn cmd_dns(ctx: &Context, msg: &Message, state: &AppState) {
    match state.host_admin.cloudflare_dns().await {
        Ok(resp) => {
            if resp.records.is_empty() {
                reply_text(
                    ctx,
                    msg,
                    format!("Nenhum registro DNS encontrado para {}.", resp.zone.name),
                )
                .await;
                return;
            }
            let mut grouped: BTreeMap<String, Vec<&CloudflareDnsRecord>> = BTreeMap::new();
            for rec in &resp.records {
                grouped
                    .entry(rec.record_type.clone())
                    .or_default()
                    .push(rec);
            }
            let mut embeds = Vec::new();
            let mut current = CreateEmbed::new()
                .color(EMBED_COLOR)
                .title(format!("Cloudflare DNS — {}", resp.zone.name))
                .description(format!(
                    "**Status:** {}\n**Registros:** {}\n**Zona:** `{}`",
                    resp.zone.status,
                    resp.records.len(),
                    resp.zone.id
                ))
                .timestamp(Timestamp::now());
            let mut field_count = 0usize;

            for (rtype, recs) in grouped {
                let mut chunks: Vec<String> = Vec::new();
                let mut buf = String::new();
                for rec in recs {
                    let formatted: String = format_dns_record(rec).chars().take(1000).collect();
                    if buf.len() + formatted.len() + 2 > 1000 {
                        if !buf.is_empty() {
                            chunks.push(std::mem::take(&mut buf));
                        }
                        buf = formatted;
                    } else {
                        if !buf.is_empty() {
                            buf.push_str("\n\n");
                        }
                        buf.push_str(&formatted);
                    }
                }
                if !buf.is_empty() {
                    chunks.push(buf);
                }
                let total = chunks.len();
                for (idx, chunk) in chunks.into_iter().enumerate() {
                    if field_count >= 20 {
                        embeds.push(current);
                        current = CreateEmbed::new()
                            .color(EMBED_COLOR)
                            .title(format!("Cloudflare DNS — {} (continuação)", resp.zone.name));
                        field_count = 0;
                    }
                    let name = if total > 1 {
                        format!("{rtype} ({}/{total})", idx + 1)
                    } else {
                        rtype.clone()
                    };
                    current = current.field(name, chunk, false);
                    field_count += 1;
                }
            }
            embeds.push(current);

            for batch in embeds.chunks(10) {
                reply_embeds(ctx, msg, batch.to_vec()).await;
            }
        }
        Err(err) => {
            if err.contains("Configure CLOUDFLARE_API_TOKEN") {
                reply_text(ctx, msg, err).await;
            } else {
                let embed = CreateEmbed::new()
                    .color(COLOR_ERROR)
                    .title("Cloudflare DNS — Erro")
                    .description(format!(
                        "Não foi possível consultar a Cloudflare.\n\n`{}`",
                        err.chars().take(1500).collect::<String>()
                    ));
                reply_embeds(ctx, msg, vec![embed]).await;
            }
        }
    }
}

async fn cmd_dns_sync(ctx: &Context, msg: &Message, state: &AppState) {
    let cfg = match validate_n8n_webhook_config(
        state.host_admin.config.n8n_dns_webhook_url.as_deref(),
        state.host_admin.config.n8n_dns_webhook_token.as_deref(),
        state.host_admin.config.n8n_dns_timeout_seconds,
    ) {
        Ok(c) => c,
        Err(err) => {
            reply_text(ctx, msg, err).await;
            return;
        }
    };

    let waiting_embed = CreateEmbed::new()
        .color(COLOR_WARNING)
        .title("Cloudflare — DNS Sync")
        .description(format!(
            "Sincronização solicitada. Aguardando a resposta do workflow (até {} segundos)...",
            cfg.timeout_seconds
        ));
    let Ok(mut status_msg) = msg
        .channel_id
        .send_message(
            &ctx.http,
            CreateMessage::new()
                .embed(waiting_embed)
                .reference_message(msg)
                .allowed_mentions(no_mentions()),
        )
        .await
    else {
        return;
    };

    let actor = msg.author.id.get().to_string();
    let guild_str = msg.guild_id.map(|g| g.get().to_string());
    let outcome = match state
        .host_admin
        .trigger_dns_sync(&actor, "discord", guild_str.as_deref())
        .await
    {
        Ok(o) => o,
        Err(err) => {
            let _ = status_msg
                .edit(
                    &ctx.http,
                    EditMessage::new()
                        .content(err)
                        .embeds(Vec::new())
                        .allowed_mentions(no_mentions()),
                )
                .await;
            return;
        }
    };

    let color = match outcome.kind {
        DnsSyncResultKind::Success => COLOR_SUCCESS,
        DnsSyncResultKind::Error => COLOR_ERROR,
        DnsSyncResultKind::Pending | DnsSyncResultKind::Unknown => COLOR_WARNING,
    };
    let mut embed = CreateEmbed::new()
        .color(color)
        .title("Cloudflare — DNS Sync")
        .description(outcome.description);
    if let Some(updated) = outcome.updated {
        embed = embed.field(
            "Resultado",
            if updated {
                "DNS atualizado"
            } else {
                "Já estava sincronizado"
            },
            true,
        );
    }
    if let Some(ipv6) = outcome.ipv6 {
        embed = embed.field("IPv6", format!("`{ipv6}`"), true);
    }
    embed = embed
        .field("Solicitação", outcome.request_id, false)
        .timestamp(Timestamp::now());

    let _ = status_msg
        .edit(
            &ctx.http,
            EditMessage::new()
                .embed(embed)
                .allowed_mentions(no_mentions()),
        )
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuses_existing_bot_prefix_without_breaking_media_commands() {
        assert_eq!(
            parse_host_admin_command("!pentelho logs n8n", "!pentelho"),
            Some(("logs".to_owned(), vec!["n8n"]))
        );
        assert_eq!(
            parse_host_admin_command("!pentelho stop n8n", "!pentelho"),
            Some(("stop".to_owned(), vec!["n8n"]))
        );
        // Media commands must NOT be intercepted.
        assert_eq!(
            parse_host_admin_command("!pentelho stop", "!pentelho"),
            None
        );
        assert_eq!(
            parse_host_admin_command("!pentelho play song", "!pentelho"),
            None
        );
        assert_eq!(
            parse_host_admin_command("!pentelho help", "!pentelho"),
            None
        );
        assert_eq!(
            parse_host_admin_command("!pentelho status", "!pentelho"),
            Some(("status".to_owned(), vec![]))
        );
        assert_eq!(
            parse_host_admin_command("!rasp containers", "!pentelho"),
            None
        );
    }

    #[test]
    fn exposes_only_active_host_commands() {
        for required in [
            "dashboard",
            "status",
            "network",
            "disk",
            "containers",
            "logs",
            "start",
            "stop",
            "restart",
            "dns",
            "dns-sync",
        ] {
            assert!(
                HOST_COMMANDS.iter().any(|c| c.name == required),
                "missing command {required}"
            );
        }
        for removed in ["minecraft", "health", "updates", "host-help", "host-status"] {
            assert!(
                !HOST_COMMANDS.iter().any(|c| c.name == removed),
                "removed command {removed} should not exist"
            );
        }
    }
}

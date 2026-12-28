use std::num::NonZeroU64;

use crate::infrastructure::db::Database;
use crate::shared::error::AppResult;

/// Stores the unsigned Discord ID as text so SQLite cannot truncate it.
pub fn record_guild(db: &Database, guild_id: NonZeroU64) -> AppResult<()> {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO discord_guilds (guild_id) VALUES (?1) ON CONFLICT(guild_id) DO NOTHING",
            [guild_id.to_string()],
        )?;
        Ok(())
    })
}

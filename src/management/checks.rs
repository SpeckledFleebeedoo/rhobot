use poise::serenity_prelude as serenity;
use sqlx::{Pool, Sqlite};
use tracing::info;

use crate::{Context, Data, Error, database, management::ManagementError};

#[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
pub async fn is_mod(ctx: poise::Context<'_, Data, Error>) -> Result<bool, Error> {
    let Some(member) = &ctx.author_member().await else {
        info!("Mod check failed: Member not found");
        return Ok(false);
    };
    let Some(guild) = ctx.partial_guild().await else {
        info!("Mod check failed: Guild not found");
        return Ok(false);
    };
    let Some(channel_base) = &ctx.channel().await else {
        return Ok(false);
    };
    let user_permissions = match channel_base {
        serenity::Channel::GuildViewable(guild_channel) => {
            guild.user_permissions_in(guild_channel, member)
        }
        serenity::Channel::GuildObfuscated(obfuscated_channel) => {
            guild.user_permissions_in(obfuscated_channel, member)
        }
        serenity::Channel::GuildThread(guild_thread) => guild.user_permissions_in(
            &guild_thread
                .parent_id
                .to_guild_channel(ctx, Some(guild.id))
                .await
                .unwrap(),
            member,
        ),
        _ => {
            info!("Mod check failed: Not in guild channel");
            return Ok(false);
        }
    };
    if user_permissions.contains(serenity::Permissions::ADMINISTRATOR) {
        info!("Mod check succeeded: User has admin permissions");
        return Ok(true);
    }
    let db = &ctx.data().database;
    let server_id = guild.id.get() as i64;
    let Some(modrole) = database::get_modrole(db, server_id).await? else {
        info!("Mod check failed: Could not find modrole for server");
        return Ok(false);
    };
    let has_role = member
        .user
        .has_role(ctx.http(), guild.id, serenity::RoleId::from(modrole as u64))
        .await?;
    if has_role {
        info!("Mod check succeeded: user has mod role");
        Ok(true)
    } else {
        info!("Mod check failed: User does not have modrole");
        Ok(false)
    }
}

pub async fn is_mod_interaction(
    interaction: &serenity::ComponentInteraction,
    db: &Pool<Sqlite>,
) -> bool {
    let Some(ref member) = interaction.member else {
        return false;
    };
    let Some(permissions) = member.permissions else {
        return false;
    };
    if permissions.contains(serenity::Permissions::ADMINISTRATOR) {
        return true;
    }
    let Some(guild) = interaction.guild_id else {
        return false;
    };
    let server_id = guild.get().cast_signed();
    let Ok(Some(modrole)) = database::get_modrole(db, server_id).await else {
        return false;
    };
    if member
        .roles
        .contains(&serenity::RoleId::from(modrole.cast_unsigned()))
    {
        return true;
    }
    false
}

pub async fn is_owner(ctx: Context<'_>, user: serenity::User) -> Result<bool, ManagementError> {
    let Some(owner) = ctx.http().get_current_application_info().await?.owner else {
        return Err(ManagementError::OwnerVerificationFailed)?;
    };
    Ok(user == owner)
}

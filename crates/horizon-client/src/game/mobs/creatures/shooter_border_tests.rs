//! `Projectile.mayInteract` for a player's projectile is the player's own
//! `ServerPlayer.mayInteract`, world border included: outside it a player's
//! flaming arrow lights no TNT (`TntBlock.onProjectileHit`) and their shot
//! breaks no decorated pot (`DecoratedPotBlock.onProjectileHit`).
use super::*;
use horizon_client::arrows::{ArrowEvent, BlockReaction};

const POS: [i32; 3] = [4, 64, 4];

fn place(game: &mut Game<'_>, name: &str) {
    let state = game.pack.assets.registry.default_state(name).unwrap();
    game.world.set(POS[0], POS[1], POS[2], state).unwrap();
}

fn block(game: &Game<'_>) -> String {
    let state = game.world.block(POS[0], POS[1], POS[2]);
    game.res.facts().get(state).name.to_string()
}

/// What a player's burning arrow that struck the TNT at `POS` asks for.
fn flaming_arrow_hits_tnt(game: &mut Game<'_>) {
    arrow_hits_tnt(game, Some(Who::Player), None);
}

/// The same arrow shot by a guest: during the tick its owner is the guest's
/// entity (`tick_projectiles_now`), and `guest` names the guest.
fn guest_flaming_arrow_hits_tnt(game: &mut Game<'_>) {
    arrow_hits_tnt(game, Some(Who::Mob(5)), Some(1));
}

fn arrow_hits_tnt(game: &mut Game<'_>, owner: Option<Who>, guest: Option<u32>) {
    game.arrow_event(
        Vec3::new(4.5, 65.0, 4.5),
        ArrowEvent::Block {
            pos: BlockPos::new(POS[0], POS[1], POS[2]),
            reaction: BlockReaction::PrimeTnt,
            owner,
            guest,
        },
    );
}

/// A player's snowball striking the block at `POS`.
fn snowball_hits(game: &mut Game<'_>) {
    let mut snowball = Projectile::new(ProjectileKind::Snowball, Vec3::ZERO, Some(Who::Player));
    snowball.id = 77;
    game.projectile_breaks_block(&snowball, POS);
}

#[test]
#[ignore = "daily"]
fn outside_the_world_border_a_players_projectile_lights_no_tnt_and_breaks_no_pot() {
    let mut resources = None;
    let mut game = crate::game::game_tests::tests::server_game(&mut resources);
    // `/worldborder center 1000 1000` and `/worldborder set 100`.
    game.border.set_center([1000.0, 1000.0]);
    game.border.set_size(100.0);
    place(&mut game, "minecraft:tnt");
    flaming_arrow_hits_tnt(&mut game);
    assert_eq!(block(&game), "minecraft:tnt", "the TNT is not lit");
    guest_flaming_arrow_hits_tnt(&mut game);
    assert_eq!(block(&game), "minecraft:tnt", "nor by a guest's arrow");
    place(&mut game, "minecraft:decorated_pot");
    snowball_hits(&mut game);
    assert_eq!(block(&game), "minecraft:decorated_pot", "the pot stays");

    // Inside the border the same hits go through.
    game.border.set_center([0.0, 0.0]);
    snowball_hits(&mut game);
    assert_eq!(block(&game), "minecraft:air", "the pot breaks");
    place(&mut game, "minecraft:tnt");
    flaming_arrow_hits_tnt(&mut game);
    assert_eq!(block(&game), "minecraft:air", "the TNT is lit");
}

/// `Projectile.mayInteract` of a player's arrow is `ServerPlayer.mayInteract`:
/// a non-operator guest's flaming arrow inside the spawn protection radius
/// lights no TNT, while the same arrow outside it does and an operator's does
/// inside it.
#[test]
#[ignore = "daily"]
fn a_guest_flaming_arrow_lights_no_tnt_inside_spawn_protection() {
    let mut resources = None;
    let mut game = crate::game::game_tests::tests::server_game(&mut resources);
    game.options.execution_role = crate::game::execution_role::ExecutionRole::DedicatedServer;
    game.build_registries();
    game.set_allow_commands(true);
    // The world spawn sits on the TNT's block, and a radius of 16 protects it.
    assert!(game.run_command("setworldspawn 4 64 4"));
    let host = game.lan_host(
        crate::game::lan::LanSettings {
            port: 0,
            guest_commands: true,
            force_game_mode: false,
        },
        horizon_client::lan::NetConfig {
            announce: false,
            ..horizon_client::lan::NetConfig::loopback(0, "shooter-spawn-protection-test".into(), 2)
        },
        horizon_client::lan::hub::HubConfig {
            default_game_mode: 0,
            guest_commands: true,
            force_game_mode: false,
            hardcore: false,
            view_distance: 2,
            simulation_distance: 2,
            dimension: "minecraft:overworld".into(),
            allow_flight: false,
            seed: 0,
            max_players: 2,
            integrated: false,
            levels: Default::default(),
            level_seeds: Default::default(),
        },
    );
    let _ = host;
    let host = game.lan.as_mut().unwrap();
    host.hub.spawn_protection = 16;
    // Someone else is an operator, so the radius holds; the guest is not one.
    host.hub.ops.insert(900, 4);
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut guest = horizon_client::lan::guest::Guest::new(
        horizon_client::lan::Joined {
            conn: 1,
            uuid: 424,
            name: "ArrowGuest".into(),
            properties: Vec::new(),
            info: horizon_protocol::packets::configuration::ClientInformation::new(2),
            brand: "test".into(),
            sender: horizon_client::lan::PlayerSender::new(tx, std::sync::Arc::default()),
            latency: std::sync::Arc::new(std::sync::atomic::AtomicI32::new(0)),
            address: "127.0.0.1:25565".parse().unwrap(),
            expected: false,
        },
        700,
        [8.5, 64.0, 8.5],
        2,
    );
    guest.dimension = "minecraft:overworld".into();
    guest.placed = true;
    guest.loaded = true;
    game.lan.as_mut().unwrap().hub.guests.push(guest);

    // Inside the radius: the guest's flaming arrow lights nothing.
    place(&mut game, "minecraft:tnt");
    arrow_hits_tnt(&mut game, Some(Who::Mob(5)), Some(1));
    assert_eq!(block(&game), "minecraft:tnt", "the TNT is not lit inside the radius");

    // The spawn moved away: the same arrow lights it.
    assert!(game.run_command("setworldspawn 1000 64 1000"));
    arrow_hits_tnt(&mut game, Some(Who::Mob(5)), Some(1));
    assert_eq!(block(&game), "minecraft:air", "outside the radius the TNT is lit");

    // The guest as an operator, spawn back in the square: it lights it.
    assert!(game.run_command("setworldspawn 4 64 4"));
    game.lan.as_mut().unwrap().hub.ops.insert(424, 4);
    place(&mut game, "minecraft:tnt");
    arrow_hits_tnt(&mut game, Some(Who::Mob(5)), Some(1));
    assert_eq!(block(&game), "minecraft:air", "an operator's arrow lights it inside");
}
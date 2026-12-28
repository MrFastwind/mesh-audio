use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use mesh_audio_core::protocol::{parse, MessageType};
use mesh_audio_core::{Addr, Config, Engine, Host, PlayerCommand, Role, State, Status};

#[derive(Debug, Clone, PartialEq, Eq)]
struct PcmCall {
    samples: Vec<i16>,
    frames: usize,
    channels: u8,
    sample_rate: u32,
}

#[derive(Default)]
struct MockShared {
    packets: Vec<(Addr, Vec<u8>)>,
    bt_connects: Vec<[u8; 6]>,
    bt_disconnects: usize,
    pcm: Vec<PcmCall>,
    states: Vec<(State, Role, u32)>,
    routes: Vec<(State, Role, u32, u32)>,
    player_commands: Vec<PlayerCommand>,
}

struct MockHost {
    shared: Rc<RefCell<MockShared>>,
}

impl Host for MockHost {
    fn send_packet(&mut self, dst: &Addr, packet: &[u8]) -> Result<(), Status> {
        self.shared
            .borrow_mut()
            .packets
            .push((*dst, packet.to_vec()));
        Ok(())
    }

    fn bt_connect(&mut self, endpoint: [u8; 6]) -> Result<(), Status> {
        self.shared.borrow_mut().bt_connects.push(endpoint);
        Ok(())
    }

    fn bt_disconnect(&mut self) -> Result<(), Status> {
        self.shared.borrow_mut().bt_disconnects += 1;
        Ok(())
    }

    fn bt_write_pcm(
        &mut self,
        samples: &[i16],
        frames: usize,
        channels: u8,
        sample_rate: u32,
    ) -> Result<(), Status> {
        self.shared.borrow_mut().pcm.push(PcmCall {
            samples: samples.to_vec(),
            frames,
            channels,
            sample_rate,
        });
        Ok(())
    }

    fn state_changed(&mut self, state: State, role: Role, epoch: u32) {
        self.shared.borrow_mut().states.push((state, role, epoch));
    }

    fn audio_route_changed(
        &mut self,
        state: State,
        role: Role,
        gateway_id: u32,
        _gateway: Option<&Addr>,
        epoch: u32,
        _routing_mode: mesh_audio_core::AudioRoutingMode,
    ) {
        self.shared
            .borrow_mut()
            .routes
            .push((state, role, gateway_id, epoch));
    }

    fn player_command_received(&mut self, command: PlayerCommand) {
        self.shared.borrow_mut().player_commands.push(command);
    }
}

struct Node {
    id: u32,
    engine: Engine<MockHost>,
    shared: Rc<RefCell<MockShared>>,
    control_addr: Addr,
    audio_addr: Addr,
    endpoint: [u8; 6],
}

fn base_config(id: u32, bt_capable: bool) -> Config {
    Config {
        device_id: id,
        control_port: 47000 + id as u16 * 10,
        audio_port: 47001 + id as u16 * 10,
        bt_capable,
        bt_endpoint: [0, 0, 0, 0, 0, 0],
        heartbeat_ms: 100,
        peer_timeout_ms: 300,
        switch_margin_pct: 15,
        dwell_ms: 100,
        cooldown_ms: 200,
    }
}

fn make_node(
    id: u32,
    bt_capable: bool,
    quality: u8,
    location: Option<(i32, i32, i32)>,
    config_override: Option<Config>,
) -> Node {
    let mut config = config_override.unwrap_or_else(|| base_config(id, bt_capable));
    config.device_id = id;
    config.bt_capable = bt_capable;
    let endpoint = [0x02, 0xaa, 0xbb, 0xcc, 0xdd, 0x10 + id as u8];
    if bt_capable {
        config.bt_endpoint = endpoint;
    }
    let shared = Rc::new(RefCell::new(MockShared::default()));
    let mut engine = Engine::new(
        config,
        MockHost {
            shared: shared.clone(),
        },
    )
    .unwrap();
    engine.up().unwrap();
    if bt_capable {
        engine.on_bt_link(true, endpoint, -50, quality, 0).unwrap();
    }
    if let Some((x, y, z)) = location {
        engine.on_location(x, y, z, 0, 0).unwrap();
    }
    let mut ip = [0u8; 16];
    ip[0] = 127;
    ip[3] = 1;
    Node {
        id,
        engine,
        shared,
        control_addr: Addr {
            family: 4,
            port: config.control_port,
            addr: ip,
        },
        audio_addr: Addr {
            family: 4,
            port: config.audio_port,
            addr: ip,
        },
        endpoint,
    }
}

fn pump(nodes: &mut [Node], now_us: u64, active: &[bool]) {
    let mut queue: VecDeque<(usize, usize, Addr, Vec<u8>)> = VecDeque::new();
    for (i, node) in nodes.iter_mut().enumerate() {
        if active[i] {
            node.engine.tick(now_us).unwrap();
        }
    }
    for _ in 0..16 {
        let mut added = false;
        for (i, node) in nodes.iter_mut().enumerate() {
            if !active[i] {
                node.shared.borrow_mut().packets.clear();
                continue;
            }
            let packets = std::mem::take(&mut node.shared.borrow_mut().packets);
            for (dst, bytes) in packets {
                queue.push_back((i, i, dst, bytes));
                added = true;
            }
        }
        if !added {
            break;
        }
        while let Some((src_idx, _, dst, bytes)) = queue.pop_front() {
            let header = match parse(&bytes) {
                Ok(d) => d.header,
                Err(_) => continue,
            };
            let src_addr = if header.msg_type == MessageType::Audio {
                nodes[src_idx].audio_addr
            } else {
                nodes[src_idx].control_addr
            };
            for (j, node) in nodes.iter_mut().enumerate() {
                if j == src_idx || !active[j] {
                    continue;
                }
                let target = dst.is_broadcast() || node.id == header.destination_id;
                if target {
                    let _ = node.engine.recv_packet(&src_addr, &bytes, now_us);
                }
            }
        }
        for (i, node) in nodes.iter_mut().enumerate() {
            if active[i] {
                node.engine.tick(now_us).unwrap();
            }
        }
    }
}

fn ms(v: u64) -> u64 {
    v * 1000
}

fn pair_all(nodes: &mut [Node]) {
    let ids: Vec<u32> = nodes.iter().map(|n| n.id).collect();
    for node in nodes.iter_mut() {
        for id in &ids {
            if *id != node.id {
                node.engine.add_paired_device(*id).unwrap();
            }
        }
    }
}

#[test]
fn startup_elects_best_scoring_candidate() {
    let mut nodes = vec![
        make_node(1, true, 50, Some((0, 0, 0)), None),
        make_node(2, true, 100, Some((0, 0, 0)), None),
        make_node(3, false, 0, None, None),
    ];
    pair_all(&mut nodes);
    let active = [true, true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);

    let a = nodes[0].engine.snapshot();
    let b = nodes[1].engine.snapshot();
    let c = nodes[2].engine.snapshot();
    assert_eq!(b.role, Role::Gateway);
    assert_eq!(b.gateway_id, 2);
    assert_eq!(b.epoch, 1);
    assert_eq!(a.gateway_id, 2);
    assert_eq!(a.role, Role::Candidate);
    assert_eq!(a.state, State::Up);
    assert_eq!(c.gateway_id, 2);
    assert_eq!(c.state, State::Up);
}

#[test]
fn challenger_below_margin_does_not_switch() {
    let mut nodes = vec![
        make_node(1, true, 50, Some((0, 0, 0)), None),
        make_node(2, true, 30, Some((0, 0, 0)), None),
    ];
    pair_all(&mut nodes);
    let active = [true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);
    assert_eq!(nodes[0].engine.snapshot().role, Role::Gateway);
    assert_eq!(nodes[0].engine.snapshot().gateway_id, 1);

    let endpoint = nodes[1].endpoint;
    nodes[1]
        .engine
        .on_bt_link(true, endpoint, -50, 55, ms(100))
        .unwrap();
    for t in (200..=1200).step_by(100) {
        pump(&mut nodes, ms(t), &active);
    }
    let a = nodes[0].engine.snapshot();
    let b = nodes[1].engine.snapshot();
    assert_eq!(a.role, Role::Gateway);
    assert_eq!(a.gateway_id, 1);
    assert_eq!(a.epoch, 1);
    assert_eq!(b.gateway_id, 1);
}

#[test]
fn challenger_above_margin_switches_after_dwell_and_cooldown() {
    let mut nodes = vec![
        make_node(1, true, 50, Some((0, 0, 0)), None),
        make_node(2, true, 30, Some((0, 0, 0)), None),
    ];
    pair_all(&mut nodes);
    let active = [true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);
    assert_eq!(nodes[0].engine.snapshot().gateway_id, 1);

    let endpoint = nodes[1].endpoint;
    nodes[1]
        .engine
        .on_bt_link(true, endpoint, -50, 100, ms(100))
        .unwrap();
    for t in [200, 300, 400] {
        pump(&mut nodes, ms(t), &active);
    }
    assert_eq!(nodes[0].engine.snapshot().gateway_id, 1);
    assert_eq!(nodes[0].engine.snapshot().epoch, 1);

    pump(&mut nodes, ms(500), &active);
    let a = nodes[0].engine.snapshot();
    let b = nodes[1].engine.snapshot();
    assert_eq!(b.role, Role::Gateway);
    assert_eq!(b.gateway_id, 2);
    assert_eq!(b.epoch, 2);
    assert_eq!(a.gateway_id, 2);
    assert_eq!(a.role, Role::Candidate);
    assert_eq!(a.epoch, 2);
}

#[test]
fn heartbeat_timeout_triggers_hard_failover() {
    let mut nodes = vec![
        make_node(1, true, 100, Some((0, 0, 0)), None),
        make_node(2, true, 30, Some((0, 0, 0)), None),
        make_node(3, false, 0, None, None),
    ];
    pair_all(&mut nodes);
    let active = [true, true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);
    assert_eq!(nodes[0].engine.snapshot().role, Role::Gateway);
    assert_eq!(nodes[1].engine.snapshot().gateway_id, 1);

    let active_after = [false, true, true];
    for t in [200, 300, 400, 500, 600] {
        pump(&mut nodes, ms(t), &active_after);
    }
    let b = nodes[1].engine.snapshot();
    let c = nodes[2].engine.snapshot();
    assert_eq!(b.role, Role::Gateway);
    assert_eq!(b.gateway_id, 2);
    assert_eq!(b.epoch, 2);
    assert_eq!(c.gateway_id, 2);
    assert_eq!(c.state, State::Up);
}

#[test]
fn stepdown_and_bt_loss_trigger_hard_failover() {
    let mut nodes = vec![
        make_node(1, true, 100, Some((0, 0, 0)), None),
        make_node(2, true, 30, Some((0, 0, 0)), None),
    ];
    pair_all(&mut nodes);
    let active = [true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);
    assert_eq!(nodes[0].engine.snapshot().gateway_id, 1);

    let endpoint = nodes[0].endpoint;
    nodes[0]
        .engine
        .on_bt_link(false, endpoint, -90, 0, ms(200))
        .unwrap();
    assert_eq!(nodes[0].engine.snapshot().state, State::Migrating);
    pump(&mut nodes, ms(200), &active);
    pump(&mut nodes, ms(300), &active);
    let a = nodes[0].engine.snapshot();
    let b = nodes[1].engine.snapshot();
    assert_eq!(b.role, Role::Gateway);
    assert_eq!(b.gateway_id, 2);
    assert_eq!(b.epoch, 2);
    assert_eq!(a.gateway_id, 2);
}

#[test]
fn endpoint_change_increments_epoch_and_reconnects() {
    let mut nodes = vec![
        make_node(1, true, 100, Some((0, 0, 0)), None),
        make_node(2, true, 30, Some((0, 0, 0)), None),
    ];
    pair_all(&mut nodes);
    let active = [true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);
    assert_eq!(nodes[0].engine.snapshot().epoch, 1);

    let new_ep = [1, 2, 3, 4, 5, 6];
    nodes[0]
        .engine
        .on_endpoint_changed(new_ep, ms(200))
        .unwrap();
    pump(&mut nodes, ms(200), &active);
    let a = nodes[0].engine.snapshot();
    let b = nodes[1].engine.snapshot();
    assert_eq!(a.role, Role::Gateway);
    assert_eq!(a.epoch, 2);
    assert_eq!(b.gateway_id, 1);
    assert_eq!(b.epoch, 2);
    assert!(nodes[0].shared.borrow().bt_connects.contains(&new_ep));
}

#[test]
fn audio_flows_from_source_to_gateway_and_gateway_to_local_output() {
    let mut nodes = vec![
        make_node(1, true, 100, Some((0, 0, 0)), None),
        make_node(2, false, 0, None, None),
    ];
    pair_all(&mut nodes);
    let active = [true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);
    assert_eq!(nodes[0].engine.snapshot().gateway_id, 1);

    nodes[0].shared.borrow_mut().packets.clear();
    nodes[1].shared.borrow_mut().packets.clear();
    let samples: Vec<i16> = (0..300 * 2).map(|i| (i % 1000) as i16 - 500).collect();
    nodes[1]
        .engine
        .on_capture_pcm(&samples, 300, 2, 48_000, ms(150))
        .unwrap();
    let sent: Vec<_> = nodes[1].shared.borrow().packets.clone();
    assert!(!sent.is_empty());
    assert!(sent.iter().all(|(_, bytes)| {
        parse(bytes)
            .map(|d| d.header.msg_type == MessageType::Audio)
            .unwrap_or(false)
    }));
    pump(&mut nodes, ms(200), &active);
    pump(&mut nodes, ms(250), &active);
    let received = nodes[0].shared.borrow().pcm.clone();
    assert!(!received.is_empty());
    let mut received_samples = Vec::new();
    for call in &received {
        assert_eq!(call.channels, 2);
        assert_eq!(call.sample_rate, 48_000);
        assert_eq!(call.samples.len(), call.frames * 2);
        received_samples.extend_from_slice(&call.samples);
    }
    assert_eq!(received_samples, samples);

    let local = vec![1i16, -1, 2, -2];
    nodes[0]
        .engine
        .on_capture_pcm(&local, 2, 2, 48_000, ms(210))
        .unwrap();
    nodes[0].engine.tick(ms(250)).unwrap();
    let last = nodes[0].shared.borrow().pcm.last().cloned().unwrap();
    assert_eq!(last.samples, local);
    assert_eq!(last.frames, 2);
}

#[test]
fn gateway_mixes_local_audio_with_remote_stream() {
    let mut nodes = vec![
        make_node(1, true, 100, None, None),
        make_node(2, false, 0, None, None),
    ];
    pair_all(&mut nodes);
    let active = [true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);
    assert_eq!(nodes[0].engine.snapshot().role, Role::Gateway);
    nodes[0].shared.borrow_mut().pcm.clear();

    let remote = vec![100i16, -100, 200, -200];
    nodes[1]
        .engine
        .on_capture_pcm(&remote, 2, 2, 48_000, ms(150))
        .unwrap();
    pump(&mut nodes, ms(200), &active);
    assert!(nodes[0].shared.borrow().pcm.is_empty());

    let local = vec![10i16, 20, 30, 40];
    nodes[0]
        .engine
        .on_capture_pcm(&local, 2, 2, 48_000, ms(240))
        .unwrap();
    pump(&mut nodes, ms(250), &active);
    let received = nodes[0].shared.borrow().pcm.clone();
    let mixed = received.last().expect("mixed program output");
    assert_eq!(mixed.frames, 2);
    assert_eq!(mixed.samples, vec![110, -80, 230, -160]);
    assert!(!nodes[0].shared.borrow().routes.is_empty());
}

#[test]
fn join_request_acceptance_gossips_membership_and_take_leader() {
    let mut nodes = vec![
        make_node(1, true, 100, None, None),
        make_node(2, true, 30, None, None),
        make_node(3, false, 0, None, None),
    ];
    nodes[0].engine.add_paired_device(2).unwrap();
    nodes[1].engine.add_paired_device(1).unwrap();
    let active = [true, true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);
    assert_eq!(nodes[0].engine.snapshot().gateway_id, 1);
    assert_eq!(nodes[2].engine.snapshot().trusted_count, 1);

    pump(&mut nodes, ms(150), &active);
    let a_peers = nodes[0].engine.peers();
    let c_peer = a_peers.iter().find(|p| p.device_id == 3).unwrap();
    assert!(!c_peer.trusted);

    nodes[0].engine.accept_device(3, ms(200)).unwrap();
    pump(&mut nodes, ms(200), &active);
    let a_peer = nodes[0]
        .engine
        .peers()
        .into_iter()
        .find(|p| p.device_id == 3)
        .unwrap();
    assert!(a_peer.pairing_out);
    assert_eq!(nodes[0].engine.snapshot().trusted_count, 2);
    assert_eq!(nodes[2].engine.snapshot().trusted_count, 1);
    let a_from_c = nodes[2]
        .engine
        .peers()
        .into_iter()
        .find(|p| p.device_id == 1)
        .unwrap();
    assert!(a_from_c.join_requested);
    assert!(!a_from_c.trusted);

    nodes[2].engine.accept_device(1, ms(200)).unwrap();
    pump(&mut nodes, ms(200), &active);
    pump(&mut nodes, ms(300), &active);
    assert_eq!(nodes[0].engine.snapshot().trusted_count, 3);
    assert_eq!(nodes[1].engine.snapshot().trusted_count, 3);
    assert_eq!(nodes[2].engine.snapshot().trusted_count, 3);
    assert_eq!(nodes[2].engine.snapshot().gateway_id, 1);
    let c_peer = nodes[0]
        .engine
        .peers()
        .into_iter()
        .find(|p| p.device_id == 3)
        .unwrap();
    assert!(c_peer.trusted);
    assert!(!c_peer.join_requested);
    assert!(!c_peer.pairing_out);

    nodes[1].engine.take_leader(ms(400)).unwrap();
    pump(&mut nodes, ms(400), &active);
    let b = nodes[1].engine.snapshot();
    assert_eq!(b.role, Role::Gateway);
    assert_eq!(b.gateway_id, 2);
    assert_eq!(b.epoch, 2);
    assert_eq!(nodes[0].engine.snapshot().gateway_id, 2);
    assert_eq!(nodes[2].engine.snapshot().gateway_id, 2);
    for node in &nodes {
        assert_eq!(
            node.engine.audio_routing_mode(),
            mesh_audio_core::AudioRoutingMode::Manual
        );
    }
    // Manual takeover holds despite the old gateway keeping the better score.
    for t in (500u64..=2500).step_by(100) {
        pump(&mut nodes, ms(t), &active);
        assert_eq!(nodes[1].engine.snapshot().role, Role::Gateway);
        assert_eq!(nodes[1].engine.snapshot().gateway_id, 2);
        assert_eq!(nodes[0].engine.snapshot().gateway_id, 2);
        assert_eq!(nodes[0].engine.snapshot().epoch, 2);
    }
}

#[test]
fn audio_routing_toggle_relays_through_gateway() {
    let mut nodes = vec![
        make_node(1, true, 100, None, None),
        make_node(2, false, 0, None, None),
        make_node(3, false, 0, None, None),
    ];
    pair_all(&mut nodes);
    let active = [true, true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);
    assert_eq!(nodes[0].engine.snapshot().role, Role::Gateway);
    assert!(nodes.iter().all(|n| n.engine.audio_routing_enabled()));

    // Sender toggles off; request reaches gateway and gateway relays to all.
    nodes[1].engine.set_audio_routing(false, ms(150)).unwrap();
    pump(&mut nodes, ms(150), &active);
    pump(&mut nodes, ms(200), &active);
    for node in &nodes {
        assert!(!node.engine.audio_routing_enabled());
    }

    // Gateway toggles back on; all devices follow.
    nodes[0].engine.set_audio_routing(true, ms(250)).unwrap();
    pump(&mut nodes, ms(250), &active);
    pump(&mut nodes, ms(300), &active);
    for node in &nodes {
        assert!(node.engine.audio_routing_enabled());
    }
    // Explicit mode controls propagate through gateway too.
    nodes[2]
        .engine
        .set_audio_routing_mode(mesh_audio_core::AudioRoutingMode::Manual, ms(350))
        .unwrap();
    pump(&mut nodes, ms(350), &active);
    pump(&mut nodes, ms(400), &active);
    for node in &nodes {
        assert_eq!(
            node.engine.audio_routing_mode(),
            mesh_audio_core::AudioRoutingMode::Manual
        );
    }
    nodes[0]
        .engine
        .set_audio_routing_mode(mesh_audio_core::AudioRoutingMode::Off, ms(450))
        .unwrap();
    pump(&mut nodes, ms(450), &active);
    pump(&mut nodes, ms(500), &active);
    for node in &nodes {
        assert_eq!(
            node.engine.audio_routing_mode(),
            mesh_audio_core::AudioRoutingMode::Off
        );
    }
}

#[test]
fn non_bt_device_can_be_gateway_and_bt_quality_still_ranks_auto() {
    use mesh_audio_core::AudioRoutingMode;
    // Only non-BT devices: deterministic lowest ID becomes gateway even with score 0.
    let mut plain = vec![
        make_node(5, false, 0, None, None),
        make_node(2, false, 0, None, None),
    ];
    pair_all(&mut plain);
    let active = [true, true];
    pump(&mut plain, 0, &active);
    pump(&mut plain, ms(100), &active);
    pump(&mut plain, ms(1000), &active);
    let winner_idx = plain
        .iter()
        .position(|n| n.engine.snapshot().role == Role::Gateway)
        .expect("non-BT gateway elected");
    assert!(!plain[winner_idx].engine.config().bt_capable);
    // Promotion works on a non-BT node and switches group to MANUAL.
    let promote_idx = if winner_idx == 0 { 1 } else { 0 };
    let promote_id = plain[promote_idx].id;
    plain[promote_idx].engine.take_leader(ms(1100)).unwrap();
    for t in (1100u64..=1800).step_by(100) {
        pump(&mut plain, ms(t), &active);
    }
    let promoted = plain[promote_idx].engine.snapshot();
    assert_eq!(promoted.role, Role::Gateway);
    assert_eq!(promoted.gateway_id, promote_id);
    assert_eq!(
        plain[promote_idx].engine.audio_routing_mode(),
        AudioRoutingMode::Manual
    );
    assert_eq!(
        plain[1 - promote_idx].engine.audio_routing_mode(),
        AudioRoutingMode::Manual
    );

    // With BT-capable device present, auto mode still prefers higher BT quality.
    let mut mixed = vec![
        make_node(1, false, 0, None, None),
        make_node(3, true, 70, None, None),
    ];
    pair_all(&mut mixed);
    for t in (0u64..=1200).step_by(100) {
        pump(&mut mixed, ms(t), &active);
    }
    assert_eq!(mixed[1].engine.snapshot().gateway_id, 3);
    assert_eq!(mixed[0].engine.audio_routing_mode(), AudioRoutingMode::Auto);
}

#[test]
fn player_commands_sent_by_gateway_reach_all_devices() {
    let mut nodes = vec![
        make_node(1, true, 100, None, None),
        make_node(2, false, 0, None, None),
        make_node(3, false, 0, None, None),
    ];
    pair_all(&mut nodes);
    let active = [true, true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);
    assert_eq!(nodes[0].engine.snapshot().role, Role::Gateway);
    for node in &nodes {
        node.shared.borrow_mut().player_commands.clear();
    }
    nodes[0]
        .engine
        .send_player_command(PlayerCommand::Next, ms(150))
        .unwrap();
    pump(&mut nodes, ms(150), &active);
    pump(&mut nodes, ms(200), &active);
    for node in &nodes {
        assert_eq!(
            node.shared.borrow().player_commands,
            vec![PlayerCommand::Next]
        );
    }
    assert!(nodes[1]
        .engine
        .send_player_command(PlayerCommand::Pause, ms(250))
        .is_err());
}

#[test]
fn remote_promote_request_promotes_target_and_switches_manual() {
    use mesh_audio_core::AudioRoutingMode;
    let mut nodes = vec![
        make_node(1, true, 100, None, None),
        make_node(2, false, 0, None, None),
    ];
    pair_all(&mut nodes);
    let active = [true, true];
    for t in (0u64..=300).step_by(100) {
        pump(&mut nodes, ms(t), &active);
    }
    assert_eq!(nodes[0].engine.snapshot().role, Role::Gateway);
    nodes[0].engine.request_promote(2, ms(350)).unwrap();
    for t in (400u64..=900).step_by(100) {
        pump(&mut nodes, ms(t), &active);
    }
    assert_eq!(nodes[1].engine.snapshot().role, Role::Gateway);
    assert_eq!(nodes[1].engine.snapshot().gateway_id, 2);
    assert_eq!(nodes[0].engine.snapshot().gateway_id, 2);
    assert_eq!(
        nodes[0].engine.audio_routing_mode(),
        AudioRoutingMode::Manual
    );
    assert_eq!(
        nodes[1].engine.audio_routing_mode(),
        AudioRoutingMode::Manual
    );
}

#[test]
fn low_bt_quality_switches_gateway_bypassing_cooldown() {
    let mut cfg_a = base_config(1, true);
    cfg_a.cooldown_ms = 10_000;
    cfg_a.dwell_ms = 100;
    cfg_a.peer_timeout_ms = 600;
    let mut cfg_b = base_config(2, true);
    cfg_b.cooldown_ms = 10_000;
    cfg_b.dwell_ms = 100;
    cfg_b.peer_timeout_ms = 600;
    let mut nodes = vec![
        make_node(1, true, 100, None, Some(cfg_a)),
        make_node(2, true, 60, None, Some(cfg_b)),
    ];
    pair_all(&mut nodes);
    let active = [true, true];
    for t in (0u64..=300).step_by(100) {
        pump(&mut nodes, ms(t), &active);
    }
    assert_eq!(nodes[0].engine.snapshot().gateway_id, 1);
    let endpoint = nodes[0].endpoint;
    nodes[0]
        .engine
        .on_bt_link(true, endpoint, -80, 20, ms(400))
        .unwrap();
    for t in (400u64..=1100).step_by(100) {
        pump(&mut nodes, ms(t), &active);
    }
    assert_eq!(nodes[1].engine.snapshot().role, Role::Gateway);
    assert_eq!(nodes[1].engine.snapshot().gateway_id, 2);
    assert_eq!(nodes[0].engine.snapshot().gateway_id, 2);
}

#[test]
fn shared_bt_info_lets_new_gateway_reconnect_same_device() {
    let mut nodes = vec![
        make_node(1, true, 100, None, None),
        make_node(2, true, 30, None, None),
    ];
    pair_all(&mut nodes);
    let active = [true, true];
    for t in (0u64..=300).step_by(100) {
        pump(&mut nodes, ms(t), &active);
    }
    assert_eq!(nodes[0].engine.snapshot().role, Role::Gateway);
    let ep_a = nodes[0].endpoint;
    let ep_b = nodes[1].endpoint;
    assert_ne!(ep_a, ep_b);
    nodes[0].engine.set_bt_device_info(ep_a, "Headset");
    for t in (400u64..=700).step_by(100) {
        pump(&mut nodes, ms(t), &active);
    }
    let shared = nodes[1].engine.peer_bt_info(1).expect("shared bt info");
    assert_eq!(shared.0, ep_a);
    assert_eq!(shared.1, "Headset");
    nodes[1].engine.take_leader(ms(800)).unwrap();
    for t in (800u64..=1200).step_by(100) {
        pump(&mut nodes, ms(t), &active);
    }
    assert_eq!(nodes[1].engine.snapshot().role, Role::Gateway);
    assert_eq!(nodes[1].engine.config().bt_endpoint, ep_a);
    assert!(nodes[1].shared.borrow().bt_connects.contains(&ep_a));
    assert!(nodes[0].shared.borrow().bt_disconnects > 0);
}

#[test]
fn pairing_requires_both_sides_and_reject_or_timeout_cancels() {
    let mut nodes = vec![
        make_node(1, false, 0, None, None),
        make_node(2, false, 0, None, None),
    ];
    let active = [true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);

    nodes[0].engine.accept_device(2, ms(200)).unwrap();
    pump(&mut nodes, ms(200), &active);
    let b_peer = nodes[1]
        .engine
        .peers()
        .into_iter()
        .find(|p| p.device_id == 1)
        .unwrap();
    assert!(b_peer.join_requested);
    assert!(!b_peer.trusted);
    let a_peer = nodes[0]
        .engine
        .peers()
        .into_iter()
        .find(|p| p.device_id == 2)
        .unwrap();
    assert!(a_peer.pairing_out);
    assert!(!a_peer.trusted);
    assert_eq!(nodes[0].engine.snapshot().trusted_count, 1);
    assert_eq!(nodes[1].engine.snapshot().trusted_count, 1);

    nodes[1].engine.reject_device(1, ms(200)).unwrap();
    pump(&mut nodes, ms(200), &active);
    let a_peer = nodes[0]
        .engine
        .peers()
        .into_iter()
        .find(|p| p.device_id == 2)
        .unwrap();
    assert!(!a_peer.pairing_out);
    assert_eq!(nodes[0].engine.snapshot().trusted_count, 1);

    nodes[0].engine.accept_device(2, ms(300)).unwrap();
    pump(&mut nodes, ms(300), &active);
    pump(&mut nodes, ms(300) + 30_100_000, &active);
    let a_peer = nodes[0]
        .engine
        .peers()
        .into_iter()
        .find(|p| p.device_id == 2)
        .unwrap();
    let b_peer = nodes[1]
        .engine
        .peers()
        .into_iter()
        .find(|p| p.device_id == 1)
        .unwrap();
    assert!(!a_peer.pairing_out);
    assert!(!b_peer.join_requested);
    assert_eq!(nodes[0].engine.snapshot().trusted_count, 1);
    assert_eq!(nodes[1].engine.snapshot().trusted_count, 1);
}

#[test]
fn latency_median_updates_and_unpair_removes_member() {
    let mut nodes = vec![
        make_node(1, true, 100, None, None),
        make_node(2, true, 30, None, None),
    ];
    pair_all(&mut nodes);
    let active = [true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);
    pump(&mut nodes, ms(200), &active);
    let peer_b = nodes[0]
        .engine
        .peers()
        .into_iter()
        .find(|p| p.device_id == 2)
        .unwrap();
    assert_ne!(peer_b.latency_us, u32::MAX);
    assert!(peer_b.trusted);

    nodes[0].engine.unpair_device(2, ms(300)).unwrap();
    pump(&mut nodes, ms(300), &active);
    pump(&mut nodes, ms(400), &active);
    let peer_b = nodes[0]
        .engine
        .peers()
        .into_iter()
        .find(|p| p.device_id == 2)
        .unwrap();
    assert!(!peer_b.trusted);
    assert_eq!(nodes[0].engine.snapshot().trusted_count, 1);
    assert_eq!(nodes[1].engine.snapshot().trusted_count, 1);
}

#[test]
fn local_name_used_in_hello_and_group_capped_at_ten() {
    use mesh_audio_core::protocol::{parse_payload, Payload};
    let mut node = make_node(1, true, 100, None, None);
    node.shared.borrow_mut().packets.clear();
    node.engine.set_local_name("Host-Alpha").unwrap();
    node.engine.discover(ms(10)).unwrap();
    let packets = node.shared.borrow().packets.clone();
    let mut saw_name = false;
    for (_, bytes) in packets {
        if let Ok(decoded) = parse(&bytes) {
            if let Ok(Payload::Hello(hello)) = parse_payload(&decoded.header, decoded.payload) {
                if hello.name == "Host-Alpha" {
                    saw_name = true;
                }
            }
        }
    }
    assert!(saw_name);
    for id in 2..=10u32 {
        node.engine.add_paired_device(id).unwrap();
    }
    assert_eq!(node.engine.snapshot().trusted_count, 10);
    assert!(node.engine.add_paired_device(11).is_err());
}

#[test]
fn discovery_is_on_start_and_on_request_only() {
    let mut nodes = vec![
        make_node(1, true, 100, None, None),
        make_node(2, true, 30, None, None),
    ];
    pair_all(&mut nodes);
    let active = [true, true];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);
    for node in nodes.iter_mut() {
        node.shared.borrow_mut().packets.clear();
    }
    for t in [200, 300, 400, 500] {
        pump(&mut nodes, ms(t), &active);
    }
    let has_hello = |node: &Node| {
        node.shared.borrow().packets.iter().any(|(_, bytes)| {
            parse(bytes)
                .map(|d| d.header.msg_type == MessageType::Hello)
                .unwrap_or(false)
        })
    };
    assert!(!has_hello(&nodes[0]));
    nodes[0].engine.discover(ms(600)).unwrap();
    assert!(has_hello(&nodes[0]));
}

#[test]
fn down_keeps_bluetooth_link_untouched() {
    let mut node = make_node(1, true, 100, None, None);
    node.engine.tick(ms(100)).unwrap();
    assert_eq!(node.engine.snapshot().role, Role::Gateway);
    let before = node.shared.borrow().bt_disconnects;
    node.engine.down().unwrap();
    assert_eq!(node.shared.borrow().bt_disconnects, before);
}

#[test]
fn state_transitions_emit_and_down_drains() {
    let node = make_node(1, true, 100, Some((0, 0, 0)), None);
    let active = [true];
    let mut nodes = vec![node];
    pump(&mut nodes, 0, &active);
    pump(&mut nodes, ms(100), &active);
    assert_eq!(nodes[0].engine.snapshot().state, State::Up);
    nodes[0].engine.down().unwrap();
    assert_eq!(nodes[0].engine.snapshot().state, State::Draining);
    pump(&mut nodes, ms(101), &active);
    assert_eq!(nodes[0].engine.snapshot().state, State::Down);
    let states = &nodes[0].shared.borrow().states;
    assert!(states.iter().any(|(s, _, _)| *s == State::Starting));
    assert!(states.iter().any(|(s, _, _)| *s == State::Up));
    assert!(states.iter().any(|(s, _, _)| *s == State::Draining));
    assert!(states.iter().any(|(s, _, _)| *s == State::Down));
}

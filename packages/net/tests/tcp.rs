//! Deterministic server-side TCP over the 802.11 air: passive open, MSS 1436, 4-MSS window cap,
//! RTO retransmit timing, keepalive ACK, FIN and RST teardown, closed-port RST+ACK, malformed
//! segments, and mid-connection `Clone` / split-schedule determinism.

mod common;

use common::lan::{self, LEASE, ROUTER, TCP_ACK, TCP_FIN, TCP_PSH, TCP_RST, TCP_SYN, TcpSegment};
use common::{
    ANONCE, Air, BSSID, PASSPHRASE, Rng, STA, Script, Seen, Supplicant, clear, data_sent,
    keyed_network, ms,
};
use orbe_model::Time;
use orbe_net::{Config, Network, Security, TcpId, TcpPeer};

fn open_net(ports: &[u16]) -> Network {
    let mut cfg = Config::new(common::SSID, BSSID, common::channel(), Security::Open).unwrap();
    for &p in ports {
        cfg = cfg.with_tcp_port(p).unwrap();
    }
    Network::new(cfg)
}

#[allow(clippy::too_many_arguments)]
fn sta_tcp(
    sport: u16,
    dport: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    wnd: u16,
    mss: Option<u16>,
    payload: &[u8],
) -> Vec<u8> {
    clear(
        STA,
        BSSID,
        &lan::tcp(
            LEASE, sport, ROUTER, dport, seq, ack, flags, wnd, mss, payload,
        ),
    )
}

fn sent_tcp(air: &Air) -> Vec<(Time, TcpSegment)> {
    data_sent(air)
        .into_iter()
        .map(|f| (f.start, lan::read_tcp(&f.mpdu[24..])))
        .collect()
}

fn run_step(net: &mut Network, air: &mut Air, until: Time) {
    while let Some(stop) = net.run_until(until) {
        net.take_rows(|r| air.seen.push(Seen::Row(r.json())));
        if stop.record {
            let mut aired = None;
            net.take_aired(|f| aired = Some(f));
            if let Some(frame) = aired {
                let ack = if frame.mpdu[4..10] == STA.0 {
                    orbe_model::air::Ack::Acked
                } else {
                    orbe_model::air::Ack::None
                };
                net.acked(stop.at, ack);
                net.take_rows(|r| air.seen.push(Seen::Row(r.json())));
                air.seen.push(Seen::Aired(frame, ack));
            }
        }
    }
    net.take_rows(|r| air.seen.push(Seen::Row(r.json())));
}

fn deliver_at(net: &mut Network, air: &mut Air, at: Time, mpdu: Vec<u8>) {
    run_step(net, air, at);
    let frame = common::from_station(at, &mpdu);
    let ack = net.hear(at, &frame, common::SIGNAL);
    net.take_rows(|r| air.seen.push(Seen::Row(r.json())));
    air.seen.push(Seen::Heard(at, ack));
}

#[test]
fn handshake_multi_segment_exchange_and_fin_over_the_air() {
    let mut net = open_net(&[7000]);
    let mut air = Air::new(Script::default());

    deliver_at(&mut net, &mut air, ms(10.0), common::auth(0, 1));
    deliver_at(
        &mut net,
        &mut air,
        ms(11.0),
        common::assoc(common::SSID, None),
    );
    run_step(&mut net, &mut air, ms(20.0));

    // Passive open: SYN -> SYN+ACK (MSS 1436) -> ACK.
    let cli_isn = 0x1122_3344u32;
    deliver_at(
        &mut net,
        &mut air,
        ms(20.0),
        sta_tcp(41000, 7000, cli_isn, 0, TCP_SYN, 5760, Some(1436), &[]),
    );
    run_step(&mut net, &mut air, ms(25.0));
    let segs = sent_tcp(&air);
    assert_eq!(segs.len(), 1);
    let sa = &segs[0].1;
    assert_eq!(
        (sa.sport, sa.dport, sa.flags),
        (7000, 41000, TCP_SYN | TCP_ACK)
    );
    assert_eq!(sa.ack, cli_isn + 1);
    assert_eq!(sa.mss, Some(1436));
    let mut srv_seq = sa.seq.wrapping_add(1);
    let mut cli_seq = cli_isn.wrapping_add(1);

    assert!(
        net.tcp_accept(7000).is_none(),
        "not accepted until final ACK"
    );
    deliver_at(
        &mut net,
        &mut air,
        ms(25.0),
        sta_tcp(41000, 7000, cli_seq, srv_seq, TCP_ACK, 5760, None, &[]),
    );
    let id = net
        .tcp_accept(7000)
        .expect("accepted after 3-way handshake");
    assert_eq!(
        net.tcp_peer(id),
        Some(TcpPeer {
            sta: STA,
            ip: std::net::Ipv4Addr::from(LEASE),
            port: 41000,
            local_port: 7000,
        })
    );

    // Client sends 3000 bytes across 3 segments.
    let tx_client: Vec<u8> = (0..3000u32).map(|i| (i % 251) as u8).collect();
    for (i, chunk) in tx_client.chunks(1436).enumerate() {
        let t = ms(30.0 + i as f64 * 5.0);
        deliver_at(
            &mut net,
            &mut air,
            t,
            sta_tcp(
                41000,
                7000,
                cli_seq,
                srv_seq,
                TCP_PSH | TCP_ACK,
                5760,
                None,
                chunk,
            ),
        );
        cli_seq = cli_seq.wrapping_add(chunk.len() as u32);
    }
    run_step(&mut net, &mut air, ms(50.0));
    assert_eq!(net.tcp_readable(id), 3000);
    let got = net.tcp_read(ms(50.0), id).unwrap();
    assert_eq!(got, tx_client);

    // Server sends 3500 bytes back across 3 segments, then closes with FIN.
    let tx_server: Vec<u8> = (0..3500u32).map(|i| ((i * 7 + 3) % 253) as u8).collect();
    let prev = sent_tcp(&air).len();
    assert_eq!(net.tcp_write(ms(50.0), id, &tx_server).unwrap(), 3500);
    net.tcp_close(ms(50.0), id).unwrap();
    run_step(&mut net, &mut air, ms(60.0));

    let reply_segs: Vec<TcpSegment> = sent_tcp(&air)
        .into_iter()
        .skip(prev)
        .map(|(_, s)| s)
        .collect();
    let lengths: Vec<usize> = reply_segs.iter().map(|s| s.payload.len()).collect();
    assert_eq!(lengths, vec![1436, 1436, 628, 0]);
    assert_eq!(reply_segs[3].flags, TCP_FIN | TCP_ACK);
    let mut reassembled = Vec::new();
    for seg in &reply_segs {
        assert_eq!(seg.seq, srv_seq);
        reassembled.extend_from_slice(&seg.payload);
        srv_seq = srv_seq.wrapping_add(seg.payload.len() as u32);
        if seg.flags & TCP_FIN != 0 {
            srv_seq = srv_seq.wrapping_add(1);
        }
    }
    assert_eq!(reassembled, tx_server);

    // Client ACKs all data + FIN and sends its own FIN.
    let before_ack = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(60.0),
        sta_tcp(
            41000,
            7000,
            cli_seq,
            srv_seq,
            TCP_FIN | TCP_ACK,
            5760,
            None,
            &[],
        ),
    );
    cli_seq = cli_seq.wrapping_add(1);
    run_step(&mut net, &mut air, ms(70.0));
    let final_ack = &sent_tcp(&air)[before_ack].1;
    assert_eq!(
        (final_ack.flags, final_ack.seq, final_ack.ack),
        (TCP_ACK, srv_seq, cli_seq)
    );
    assert!(net.tcp_peer_closed(id));

    // TIME-WAIT holds the slot for 4 s and then reclaims it.
    run_step(&mut net, &mut air, ms(4059.0));
    assert!(net.tcp_peer(id).is_some());
    run_step(&mut net, &mut air, ms(4061.0));
    assert!(net.tcp_peer(id).is_none());
}

#[test]
fn in_flight_window_cap_fits_four_mss_and_respects_smaller_peer_window() {
    let mut net = open_net(&[80]);
    let mut air = Air::new(Script::default());
    deliver_at(&mut net, &mut air, ms(10.0), common::auth(0, 1));
    deliver_at(
        &mut net,
        &mut air,
        ms(11.0),
        common::assoc(common::SSID, None),
    );
    run_step(&mut net, &mut air, ms(20.0));

    // Large peer window (32768) + peer MSS 1436 -> capped at 4 * 1436 = 5744 B (4 frames).
    deliver_at(
        &mut net,
        &mut air,
        ms(20.0),
        sta_tcp(42000, 80, 100, 0, TCP_SYN, 32768, Some(1436), &[]),
    );
    run_step(&mut net, &mut air, ms(25.0));
    let srv_seq = sent_tcp(&air).last().unwrap().1.seq.wrapping_add(1);
    deliver_at(
        &mut net,
        &mut air,
        ms(25.0),
        sta_tcp(42000, 80, 101, srv_seq, TCP_ACK, 32768, None, &[]),
    );
    let id = net.tcp_accept(80).unwrap();

    let prev = sent_tcp(&air).len();
    let big = vec![0xab; 10_000];
    net.tcp_write(ms(25.0), id, &big).unwrap();
    run_step(&mut net, &mut air, ms(35.0));
    let burst: Vec<usize> = sent_tcp(&air)[prev..]
        .iter()
        .map(|(_, s)| s.payload.len())
        .collect();
    assert_eq!(burst, vec![1436, 1436, 1436, 1436]);

    // ACK the first 4 segments -> remaining 4256 B goes out in 3 segments.
    let prev = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(35.0),
        sta_tcp(
            42000,
            80,
            101,
            srv_seq.wrapping_add(5744),
            TCP_ACK,
            32768,
            None,
            &[],
        ),
    );
    run_step(&mut net, &mut air, ms(45.0));
    let rest: Vec<usize> = sent_tcp(&air)[prev..]
        .iter()
        .map(|(_, s)| s.payload.len())
        .collect();
    assert_eq!(rest, vec![1436, 1436, 1384]);

    // Small peer window (2000 < 4 * 1436) -> capped at 2000 B.
    let prev = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(50.0),
        sta_tcp(42001, 80, 200, 0, TCP_SYN, 2000, Some(1436), &[]),
    );
    run_step(&mut net, &mut air, ms(55.0));
    let srv_seq2 = sent_tcp(&air)[prev].1.seq.wrapping_add(1);
    deliver_at(
        &mut net,
        &mut air,
        ms(55.0),
        sta_tcp(42001, 80, 201, srv_seq2, TCP_ACK, 2000, None, &[]),
    );
    let id2 = net.tcp_accept(80).unwrap();
    let prev = sent_tcp(&air).len();
    net.tcp_write(ms(55.0), id2, &big).unwrap();
    run_step(&mut net, &mut air, ms(65.0));
    let small: Vec<usize> = sent_tcp(&air)[prev..]
        .iter()
        .map(|(_, s)| s.payload.len())
        .collect();
    assert_eq!(small, vec![1436, 564]);
}

#[test]
fn lost_frames_retransmit_on_rto_backoff_through_run_until() {
    let mut net = open_net(&[9000]);
    let mut air = Air::new(Script::default());
    deliver_at(&mut net, &mut air, ms(10.0), common::auth(0, 1));
    deliver_at(
        &mut net,
        &mut air,
        ms(11.0),
        common::assoc(common::SSID, None),
    );
    run_step(&mut net, &mut air, ms(20.0));

    deliver_at(
        &mut net,
        &mut air,
        ms(20.0),
        sta_tcp(43000, 9000, 500, 0, TCP_SYN, 5760, Some(1436), &[]),
    );
    run_step(&mut net, &mut air, ms(25.0));
    let srv_seq = sent_tcp(&air).last().unwrap().1.seq.wrapping_add(1);
    deliver_at(
        &mut net,
        &mut air,
        ms(25.0),
        sta_tcp(43000, 9000, 501, srv_seq, TCP_ACK, 5760, None, &[]),
    );
    let id = net.tcp_accept(9000).unwrap();

    // Write payload at 50 ms, then let the station drop all frames (never send TCP ACK) until
    // after 3 retransmissions: initial at 50 ms, RTOs at 550 ms (+500), 1550 ms (+1000),
    // 3550 ms (+2000), 7550 ms (+4000).
    let prev = sent_tcp(&air).len();
    run_step(&mut net, &mut air, ms(50.0));
    net.tcp_write(ms(50.0), id, b"retransmit-me").unwrap();
    run_step(&mut net, &mut air, ms(8000.0));

    let tries: Vec<(u64, Vec<u8>)> = sent_tcp(&air)[prev..]
        .iter()
        .map(|(t, s)| {
            assert_eq!(s.seq, srv_seq);
            (t.as_ps() / 1_000_000_000, s.payload.clone())
        })
        .collect();
    assert_eq!(tries.len(), 5, "{tries:?}");
    for ((got_ms, payload), want_ms) in tries.iter().zip([50u64, 550, 1550, 3550, 7550]) {
        assert_eq!(payload, b"retransmit-me");
        assert!(
            (*got_ms >= want_ms) && (*got_ms <= want_ms + 2),
            "expected send near {want_ms} ms, got {got_ms} ms"
        );
    }

    // Now the station ACKs -> timer stops and no further retransmits air.
    let prev = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(8000.0),
        sta_tcp(
            43000,
            9000,
            501,
            srv_seq.wrapping_add(13),
            TCP_ACK,
            5760,
            None,
            &[],
        ),
    );
    run_step(&mut net, &mut air, ms(16_000.0));
    assert_eq!(sent_tcp(&air).len(), prev);
}

#[test]
fn closed_port_gets_immediate_rst_ack_and_rst_tears_down_open_connection() {
    let mut net = open_net(&[7000]);
    let mut air = Air::new(Script::default());
    deliver_at(&mut net, &mut air, ms(10.0), common::auth(0, 1));
    deliver_at(
        &mut net,
        &mut air,
        ms(11.0),
        common::assoc(common::SSID, None),
    );
    run_step(&mut net, &mut air, ms(20.0));

    // SYN to closed port 7001 -> immediate RST+ACK.
    deliver_at(
        &mut net,
        &mut air,
        ms(20.0),
        sta_tcp(44000, 7001, 0xaaaa_0000, 0, TCP_SYN, 5760, Some(1436), &[]),
    );
    run_step(&mut net, &mut air, ms(22.0));
    let segs = sent_tcp(&air);
    assert_eq!(segs.len(), 1);
    assert!(segs[0].0 < ms(21.0));
    assert_eq!(segs[0].1.flags, TCP_RST | TCP_ACK);
    assert_eq!(segs[0].1.seq, 0);
    assert_eq!(segs[0].1.ack, 0xaaaa_0001);

    // Open connection on 7000, then peer sends RST -> immediately gone, no reply.
    let prev = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(30.0),
        sta_tcp(44001, 7000, 700, 0, TCP_SYN, 5760, Some(1436), &[]),
    );
    run_step(&mut net, &mut air, ms(32.0));
    let srv_seq = sent_tcp(&air)[prev].1.seq.wrapping_add(1);
    deliver_at(
        &mut net,
        &mut air,
        ms(32.0),
        sta_tcp(44001, 7000, 701, srv_seq, TCP_ACK, 5760, None, &[]),
    );
    let id = net.tcp_accept(7000).unwrap();
    assert!(net.tcp_is_open(id));

    let prev = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(35.0),
        sta_tcp(44001, 7000, 701, srv_seq, TCP_RST | TCP_ACK, 0, None, &[]),
    );
    run_step(&mut net, &mut air, ms(40.0));
    assert_eq!(sent_tcp(&air).len(), prev, "RST elicits no reply");
    assert!(!net.tcp_is_open(id));

    // A follow-up PSH+ACK on the torn-down 4-tuple gets RST with seq = seg.ack.
    let prev = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(40.0),
        sta_tcp(
            44001,
            7000,
            701,
            srv_seq,
            TCP_PSH | TCP_ACK,
            5760,
            None,
            b"late",
        ),
    );
    run_step(&mut net, &mut air, ms(42.0));
    let after = &sent_tcp(&air)[prev].1;
    assert_eq!((after.flags, after.seq), (TCP_RST, srv_seq));
}

#[test]
fn truncated_and_garbage_tcp_segments_do_not_corrupt_an_active_connection() {
    let mut net = open_net(&[7000]);
    let mut air = Air::new(Script::default());
    deliver_at(&mut net, &mut air, ms(10.0), common::auth(0, 1));
    deliver_at(
        &mut net,
        &mut air,
        ms(11.0),
        common::assoc(common::SSID, None),
    );
    run_step(&mut net, &mut air, ms(20.0));

    deliver_at(
        &mut net,
        &mut air,
        ms(20.0),
        sta_tcp(45000, 7000, 1000, 0, TCP_SYN, 5760, Some(1436), &[]),
    );
    run_step(&mut net, &mut air, ms(25.0));
    let srv_seq = sent_tcp(&air).last().unwrap().1.seq.wrapping_add(1);
    deliver_at(
        &mut net,
        &mut air,
        ms(25.0),
        sta_tcp(45000, 7000, 1001, srv_seq, TCP_ACK, 5760, None, &[]),
    );
    let id = net.tcp_accept(7000).unwrap();

    // Send truncated segments, corrupted TCP checksums, and out-of-order data.
    let valid_msdu = lan::tcp(
        LEASE,
        45000,
        ROUTER,
        7000,
        1001,
        srv_seq,
        TCP_PSH | TCP_ACK,
        5760,
        None,
        b"good",
    );
    // Truncated at every prefix shorter than a full TCP header.
    for cut in [0, 8, 28, 35, 47] {
        deliver_at(
            &mut net,
            &mut air,
            ms(30.0),
            clear(STA, BSSID, &valid_msdu[..cut]),
        );
    }
    // Bad TCP checksum.
    let mut bad_sum = valid_msdu.clone();
    *bad_sum.last_mut().unwrap() ^= 0xff;
    deliver_at(&mut net, &mut air, ms(31.0), clear(STA, BSSID, &bad_sum));
    // Out-of-order future data (must be ignored, not appended).
    deliver_at(
        &mut net,
        &mut air,
        ms(32.0),
        sta_tcp(
            45000,
            7000,
            1050,
            srv_seq,
            TCP_PSH | TCP_ACK,
            5760,
            None,
            b"future",
        ),
    );
    // Keepalive probe (seq == rcv_nxt - 1) gets ACK and appends nothing.
    deliver_at(
        &mut net,
        &mut air,
        ms(33.0),
        sta_tcp(45000, 7000, 1000, srv_seq, TCP_ACK, 5760, None, &[0x42]),
    );
    run_step(&mut net, &mut air, ms(35.0));
    assert_eq!(net.tcp_readable(id), 0);

    // Valid in-order segment still arrives cleanly.
    deliver_at(&mut net, &mut air, ms(35.0), clear(STA, BSSID, &valid_msdu));
    run_step(&mut net, &mut air, ms(40.0));
    assert_eq!(net.tcp_read(ms(40.0), id).unwrap(), b"good");
}

#[test]
fn clone_mid_connection_gives_identical_results_from_both_copies() {
    // Run a WPA2-PSK session with an active TCP connection that has in-flight data, RTO timer,
    // buffered RX data, and FIN/TIME-WAIT teardown, then clone at every step and also test
    // `clone_from` rewind and random `run_until` splits.
    let run_scenario = |split_seed: Option<u64>, clone_at: Option<Time>| -> (Vec<Seen>, Network) {
        let mut net = keyed_network();
        assert!(net.tcp_listen(7000), "port 7000 is free");
        let sta = Supplicant::new(PASSPHRASE);
        let mut pn = 1u64;
        let mut seal = |msdu: &[u8]| {
            let mpdu = sta.sealed(&ANONCE, pn, BSSID, msdu);
            pn += 1;
            mpdu
        };

        // Join WPA2-PSK using the scripted session prefix.
        let (mut join_script, _) = common::subnet_session();
        join_script.steps.truncate(4);
        let mut air = Air::new(join_script);
        air.run_through(&mut net, ms(50.0));

        // Open TCP connection at 55 ms.
        let cli_isn = 0x0500_0000u32;
        let syn = seal(&lan::tcp(
            LEASE,
            46000,
            ROUTER,
            7000,
            cli_isn,
            0,
            TCP_SYN,
            5760,
            Some(1436),
            &[],
        ));
        deliver_at(&mut net, &mut air, ms(55.0), syn);
        run_step(&mut net, &mut air, ms(60.0));
        let sa_frame = data_sent(&air).into_iter().last().unwrap();
        let (_, sa_msdu) = sta.open(&ANONCE, &sa_frame.mpdu).unwrap();
        let srv_seq = lan::read_tcp(&sa_msdu).seq.wrapping_add(1);

        let ack = seal(&lan::tcp(
            LEASE,
            46000,
            ROUTER,
            7000,
            cli_isn + 1,
            srv_seq,
            TCP_ACK,
            5760,
            None,
            &[],
        ));
        deliver_at(&mut net, &mut air, ms(60.0), ack);
        let id = net.tcp_accept(7000).unwrap();

        // Client sends data; server writes multi-segment reply (starts RTO timer).
        let req = seal(&lan::tcp(
            LEASE,
            46000,
            ROUTER,
            7000,
            cli_isn + 1,
            srv_seq,
            TCP_PSH | TCP_ACK,
            5760,
            None,
            b"ping-payload",
        ));
        deliver_at(&mut net, &mut air, ms(65.0), req);
        net.tcp_write(ms(65.0), id, &vec![0x33; 3000]).unwrap();

        // Advance with optional split limits and optional clone/rewind mid-flight.
        let advance =
            |net: &mut Network, air: &mut Air, from: Time, to: Time, rng: &mut Option<Rng>| {
                let mut cur = from;
                while cur < to {
                    let next = match rng {
                        Some(r) => {
                            let span = to.as_ps() - cur.as_ps();
                            if span <= 1 {
                                to
                            } else {
                                let reach = 1u64 << r.below(38);
                                Time::from_ps(cur.as_ps() + 1 + r.below(reach.min(span)))
                            }
                        }
                        None => to,
                    };
                    run_step(net, air, next);
                    cur = next;
                }
            };

        let mut rng = split_seed.map(|s| Rng(s.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1));
        if let Some(cut) = clone_at {
            advance(&mut net, &mut air, ms(65.0), cut, &mut rng);
            let copy_net = net.clone();
            let copy_air = air.clone();

            // Also test `clone_from` rewind: advance a twin ahead past RTO, then rewind.
            let mut rewound = net.clone();
            let mut scratch_air = air.clone();
            run_step(
                &mut rewound,
                &mut scratch_air,
                Time::from_ps(cut.as_ps() + 600_000_000_000),
            );
            rewound.clone_from(&net);
            assert_eq!(rewound, copy_net);

            // Continue both `copy_net` and `rewound` through RTO at 565 ms, final ACK at 600 ms,
            // close, and TIME-WAIT expiry.
            let finish = |mut n: Network, mut a: Air, mut pn_local: u64| {
                let mut seal_local = |msdu: &[u8]| {
                    let mpdu = sta.sealed(&ANONCE, pn_local, BSSID, msdu);
                    pn_local += 1;
                    mpdu
                };
                run_step(&mut n, &mut a, ms(600.0));
                assert_eq!(n.tcp_read(ms(600.0), id).unwrap(), b"ping-payload");
                n.tcp_close(ms(600.0), id).unwrap();
                let fin_ack = seal_local(&lan::tcp(
                    LEASE,
                    46000,
                    ROUTER,
                    7000,
                    cli_isn + 1 + 12,
                    srv_seq.wrapping_add(3001),
                    TCP_FIN | TCP_ACK,
                    5760,
                    None,
                    &[],
                ));
                deliver_at(&mut n, &mut a, ms(610.0), fin_ack);
                run_step(&mut n, &mut a, ms(4700.0));
                (a.seen, n)
            };

            let (seen1, net1) = finish(copy_net, copy_air, pn);
            let (seen2, net2) = finish(rewound, air, pn);
            assert_eq!(
                seen1, seen2,
                "clone and rewound clone must match at {cut:?}"
            );
            assert_eq!(net1, net2, "clone and rewound state must match at {cut:?}");
            return (seen1, net1);
        }

        advance(&mut net, &mut air, ms(65.0), ms(600.0), &mut rng);
        assert_eq!(net.tcp_read(ms(600.0), id).unwrap(), b"ping-payload");
        net.tcp_close(ms(600.0), id).unwrap();
        let fin_ack = seal(&lan::tcp(
            LEASE,
            46000,
            ROUTER,
            7000,
            cli_isn + 1 + 12,
            srv_seq.wrapping_add(3001),
            TCP_FIN | TCP_ACK,
            5760,
            None,
            &[],
        ));
        deliver_at(&mut net, &mut air, ms(610.0), fin_ack);
        advance(&mut net, &mut air, ms(610.0), ms(4700.0), &mut rng);
        (air.seen, net)
    };

    let (want_seen, want_net) = run_scenario(None, None);

    // Cloning mid-connection before RTO, right at RTO (565 ms), and between frames gives the exact
    // same frames, rows, and final state.
    for cut in [
        ms(65.5),
        ms(70.0),
        ms(564.999),
        ms(565.0),
        ms(565.001),
        ms(580.0),
    ] {
        let (got_seen, got_net) = run_scenario(None, Some(cut));
        assert_eq!(got_seen, want_seen, "clone at {cut:?}");
        assert_eq!(got_net, want_net, "clone at {cut:?}");
    }

    // Splitting `run_until` at random limits across the entire TCP exchange + RTO + TIME-WAIT
    // produces the exact same result.
    for seed in 1..=16u64 {
        let (got_seen, got_net) = run_scenario(Some(seed), None);
        assert_eq!(got_seen, want_seen, "split seed {seed}");
        assert_eq!(got_net, want_net, "split seed {seed}");
    }
}

#[test]
fn client_initiated_fin_syn_retransmit_and_zero_window_recovery() {
    let mut net = open_net(&[7000]);
    let mut air = Air::new(Script::default());
    deliver_at(&mut net, &mut air, ms(10.0), common::auth(0, 1));
    deliver_at(
        &mut net,
        &mut air,
        ms(11.0),
        common::assoc(common::SSID, None),
    );
    run_step(&mut net, &mut air, ms(20.0));

    // SYN sent at 20 ms -> SYN+ACK airs at ~20 ms; if unacked, retransmits at 520 ms.
    let prev = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(20.0),
        sta_tcp(47000, 7000, 2000, 0, TCP_SYN, 5760, Some(1436), &[]),
    );
    run_step(&mut net, &mut air, ms(600.0));
    let syn_acks: Vec<(u64, TcpSegment)> = sent_tcp(&air)[prev..]
        .iter()
        .map(|(t, s)| (t.as_ps() / 1_000_000_000, s.clone()))
        .collect();
    assert_eq!(syn_acks.len(), 2, "{syn_acks:?}");
    assert_eq!(syn_acks[0].1.flags, TCP_SYN | TCP_ACK);
    assert_eq!(syn_acks[1].1.flags, TCP_SYN | TCP_ACK);
    assert_eq!(syn_acks[0].1.seq, syn_acks[1].1.seq);
    assert!((520..=522).contains(&syn_acks[1].0), "{syn_acks:?}");
    let mut srv_seq = syn_acks[0].1.seq.wrapping_add(1);
    let mut cli_seq = 2001u32;

    // Complete handshake at 600 ms.
    deliver_at(
        &mut net,
        &mut air,
        ms(600.0),
        sta_tcp(47000, 7000, cli_seq, srv_seq, TCP_ACK, 5760, None, &[]),
    );
    let id = net.tcp_accept(7000).unwrap();

    // Fill the entire 8192-byte RX buffer so the server advertises window 0, then call tcp_read
    // and verify a window-update ACK reopens the window to 8192.
    let mut total = 0usize;
    while total < 8192 {
        let chunk_len = (8192 - total).min(1436);
        let chunk = vec![0x41; chunk_len];
        let t = ms(610.0 + (total / 1436) as f64 * 2.0);
        deliver_at(
            &mut net,
            &mut air,
            t,
            sta_tcp(
                47000,
                7000,
                cli_seq,
                srv_seq,
                TCP_PSH | TCP_ACK,
                5760,
                None,
                &chunk,
            ),
        );
        cli_seq = cli_seq.wrapping_add(chunk_len as u32);
        total += chunk_len;
    }
    run_step(&mut net, &mut air, ms(630.0));
    assert_eq!(sent_tcp(&air).last().unwrap().1.window, 0);

    // Past time is refused.
    assert!(net.tcp_read(ms(629.0), id).is_err());
    assert!(net.tcp_write(ms(629.0), id, b"x").is_err());
    assert!(net.tcp_close(ms(629.0), id).is_err());
    assert!(net.tcp_abort(ms(629.0), id).is_err());

    let prev = sent_tcp(&air).len();
    let drained = net.tcp_read(ms(630.0), id).unwrap();
    assert_eq!(drained.len(), 8192);
    run_step(&mut net, &mut air, ms(635.0));
    let wnd_update = &sent_tcp(&air)[prev].1;
    assert_eq!((wnd_update.flags, wnd_update.window), (TCP_ACK, 8192));

    // Client sends FIN (half-close -> CloseWait); server writes a final message and closes
    // (LastAck); client ACKs -> connection immediately removed.
    deliver_at(
        &mut net,
        &mut air,
        ms(640.0),
        sta_tcp(
            47000,
            7000,
            cli_seq,
            srv_seq,
            TCP_FIN | TCP_ACK,
            5760,
            None,
            &[],
        ),
    );
    cli_seq = cli_seq.wrapping_add(1);
    run_step(&mut net, &mut air, ms(645.0));
    assert!(net.tcp_peer_closed(id));
    assert!(net.tcp_is_open(id));

    let prev = sent_tcp(&air).len();
    assert_eq!(net.tcp_write(ms(645.0), id, b"bye").unwrap(), 3);
    net.tcp_close(ms(645.0), id).unwrap();
    run_step(&mut net, &mut air, ms(650.0));
    let tail: Vec<TcpSegment> = sent_tcp(&air)[prev..]
        .iter()
        .map(|(_, s)| s.clone())
        .collect();
    assert_eq!(tail.len(), 2);
    assert_eq!(tail[0].payload, b"bye");
    assert_eq!(tail[1].flags, TCP_FIN | TCP_ACK);
    srv_seq = srv_seq.wrapping_add(4);

    deliver_at(
        &mut net,
        &mut air,
        ms(650.0),
        sta_tcp(47000, 7000, cli_seq, srv_seq, TCP_ACK, 5760, None, &[]),
    );
    assert!(!net.tcp_is_open(id));
    assert!(net.tcp_peer(id).is_none());
}

fn near_ms(got: Time, want_ms: u64) -> bool {
    got.as_ps().abs_diff(want_ms.saturating_mul(1_000_000_000)) <= 10_000_000_000
}

fn join_and_handshake(
    port: u16,
    sport: u16,
    cli_isn: u32,
    wnd: u16,
    at_ms: u64,
) -> (Network, Air, TcpId, u32, u32) {
    let mut net = open_net(&[port]);
    let mut air = Air::new(Script::default());
    deliver_at(&mut net, &mut air, ms(10.0), common::auth(0, 1));
    deliver_at(
        &mut net,
        &mut air,
        ms(11.0),
        common::assoc(common::SSID, None),
    );
    run_step(&mut net, &mut air, ms(20.0));

    let from = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(at_ms as f64),
        sta_tcp(sport, port, cli_isn, 0, TCP_SYN, wnd, Some(1436), &[]),
    );
    run_step(&mut net, &mut air, ms((at_ms + 4) as f64));
    let sa = sent_tcp(&air)[from].1.clone();
    assert_eq!(sa.flags, TCP_SYN | TCP_ACK);
    let srv_seq = sa.seq.wrapping_add(1);
    let cli_seq = cli_isn.wrapping_add(1);
    deliver_at(
        &mut net,
        &mut air,
        ms((at_ms + 4) as f64),
        sta_tcp(sport, port, cli_seq, srv_seq, TCP_ACK, wnd, None, &[]),
    );
    let id = net.tcp_accept(port).expect("handshake ACK accepts");
    (net, air, id, srv_seq, cli_seq)
}

#[test]
fn zero_window_reopen_keeps_data_and_a_fresh_rto() {
    // Peer window starts at 0. One probe, then the window opens. Data must leave, and if that
    // segment is lost the next copy is 500 ms later, not on the leftover persist deadline.
    let (mut net, mut air, id, srv_seq, cli_seq) = join_and_handshake(7000, 47000, 4000, 0, 30);
    run_step(&mut net, &mut air, ms(100.0));
    let payload = b"persist-payload";
    net.tcp_write(ms(100.0), id, payload).unwrap();
    run_step(&mut net, &mut air, ms(650.0));
    let probes: Vec<Time> = sent_tcp(&air)
        .into_iter()
        .filter(|(_, s)| {
            s.payload.is_empty() && s.flags & TCP_SYN == 0 && s.seq == srv_seq.wrapping_sub(1)
        })
        .map(|(t, _)| t)
        .collect();
    assert!(
        probes.iter().any(|t| near_ms(*t, 600)),
        "expected a zero-window probe near 600 ms, got {probes:?}"
    );
    deliver_at(
        &mut net,
        &mut air,
        ms(700.0),
        sta_tcp(47000, 7000, cli_seq, srv_seq, TCP_ACK, 8000, None, &[]),
    );
    run_step(&mut net, &mut air, ms(710.0));
    let sent_at_open: Vec<Time> = sent_tcp(&air)
        .into_iter()
        .filter(|(_, s)| s.payload == payload)
        .map(|(t, _)| t)
        .collect();
    assert!(
        sent_at_open.iter().any(|t| near_ms(*t, 700)),
        "window update did not release queued bytes: {sent_at_open:?}"
    );
    run_step(&mut net, &mut air, ms(2_200.0));
    let copies: Vec<Time> = sent_tcp(&air)
        .into_iter()
        .filter(|(_, s)| s.payload == payload)
        .map(|(t, _)| t)
        .collect();
    assert!(
        copies.iter().any(|t| near_ms(*t, 1200)),
        "lost segment after a window reopen must retransmit at 500 ms, not on the persist timer; copies={copies:?}"
    );
    assert!(net.tcp_is_open(id));
}

#[test]
fn zero_window_after_six_probes_still_retransmits() {
    // After six probes the retry counter must not already be exhausted when the window opens.
    let (mut net, mut air, id, srv_seq, cli_seq) = join_and_handshake(7000, 47001, 5000, 0, 2_000);
    let payload = b"persist-payload";
    run_step(&mut net, &mut air, ms(2_100.0));
    net.tcp_write(ms(2_100.0), id, payload).unwrap();
    run_step(&mut net, &mut air, ms(18_000.0));
    let probes = sent_tcp(&air)
        .into_iter()
        .filter(|(_, s)| {
            s.payload.is_empty() && s.flags & TCP_SYN == 0 && s.seq == srv_seq.wrapping_sub(1)
        })
        .count();
    assert!(
        probes >= 6,
        "expected 6 zero-window probes before reopen, got {probes}"
    );
    deliver_at(
        &mut net,
        &mut air,
        ms(18_100.0),
        sta_tcp(47001, 7000, cli_seq, srv_seq, TCP_ACK, 8000, None, &[]),
    );
    run_step(&mut net, &mut air, ms(22_000.0));
    let copies: Vec<Time> = sent_tcp(&air)
        .into_iter()
        .filter(|(_, s)| s.dport == 47001 && s.payload == payload)
        .map(|(t, _)| t)
        .collect();
    assert!(
        copies.len() >= 2 && net.tcp_is_open(id),
        "data sent when the window reopened after 6 probes was not retransmitted: {copies:?}; open={} peer={:?}",
        net.tcp_is_open(id),
        net.tcp_peer(id)
    );
}

#[test]
fn answered_zero_window_probes_keep_the_connection() {
    // RFC 9293 MUST-37: while the peer answers zero-window probes, the sender keeps the connection.
    let (mut net, mut air, id, srv_seq, cli_seq) = join_and_handshake(7000, 47003, 7000, 0, 30);
    run_step(&mut net, &mut air, ms(100.0));
    let payload = b"still-queued";
    net.tcp_write(ms(100.0), id, payload).unwrap();
    for ack_at in [650u64, 1_650, 3_650, 7_650, 11_650, 15_650, 19_650] {
        deliver_at(
            &mut net,
            &mut air,
            ms(ack_at as f64),
            sta_tcp(47003, 7000, cli_seq, srv_seq, TCP_ACK, 0, None, &[]),
        );
    }
    run_step(&mut net, &mut air, ms(21_000.0));
    let sent = sent_tcp(&air).iter().any(|(_, s)| s.payload == payload);
    assert!(
        net.tcp_is_open(id) && net.tcp_peer(id).is_some(),
        "peer answered every zero-window probe and the connection is gone"
    );
    assert!(!sent, "data left while the window stayed 0");
    deliver_at(
        &mut net,
        &mut air,
        ms(21_100.0),
        sta_tcp(47003, 7000, cli_seq, srv_seq, TCP_ACK, 8000, None, &[]),
    );
    run_step(&mut net, &mut air, ms(21_110.0));
    let released = sent_tcp(&air).iter().any(|(_, s)| s.payload == payload);
    assert!(
        released && net.tcp_is_open(id),
        "window update after answered probes did not deliver queued bytes"
    );
}

#[test]
fn unanswered_zero_window_probes_abort_after_limit_and_persist_is_deterministic() {
    // Peer never answers any zero-window probe -> 6 probes (at 600, 1600, 3600, 7600, 11600,
    // 15600 ms), then connection is aborted at 19600 ms.
    let (mut net, mut air, id, srv_seq, cli_seq) = join_and_handshake(7000, 47004, 8000, 0, 30);
    run_step(&mut net, &mut air, ms(100.0));
    net.tcp_write(ms(100.0), id, b"unanswered").unwrap();
    run_step(&mut net, &mut air, ms(20_000.0));
    let probes: Vec<Time> = sent_tcp(&air)
        .into_iter()
        .filter(|(_, s)| {
            s.payload.is_empty() && s.flags & TCP_SYN == 0 && s.seq == srv_seq.wrapping_sub(1)
        })
        .map(|(t, _)| t)
        .collect();
    assert_eq!(probes.len(), 6, "probes={probes:?}");
    for (got, want) in probes.iter().zip([600u64, 1600, 3600, 7600, 11600, 15600]) {
        assert!(near_ms(*got, want), "probe at {got:?}, expected {want} ms");
    }
    assert!(!net.tcp_is_open(id));
    assert!(net.tcp_peer(id).is_none());
    let prev = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(20_100.0),
        sta_tcp(47004, 7000, cli_seq, srv_seq, TCP_ACK, 8000, None, &[]),
    );
    run_step(&mut net, &mut air, ms(20_104.0));
    let rst = &sent_tcp(&air)[prev].1;
    assert_eq!((rst.flags, rst.seq), (TCP_RST, srv_seq));

    // Persist -> answered probe -> reopen -> RTO clone/rewind/split determinism.
    let run_persist = |split: bool, rewind_at: Option<Time>| -> (Vec<Seen>, Network) {
        let (mut n, mut a, cid, s_seq, c_seq) = join_and_handshake(7000, 47005, 9000, 0, 30);
        let step_to = |n: &mut Network, a: &mut Air, to: Time| {
            if split {
                let mut cur = n.reached();
                while cur < to {
                    let next = to.min(Time::from_ps(cur.as_ps() + 137_000_000_000));
                    run_step(n, a, next);
                    cur = next;
                }
            } else {
                run_step(n, a, to);
            }
        };
        step_to(&mut n, &mut a, ms(100.0));
        n.tcp_write(ms(100.0), cid, b"persist-det").unwrap();
        if let Some(cut) = rewind_at {
            step_to(&mut n, &mut a, cut);
            let saved_n = n.clone();
            let saved_a = a.clone();
            run_step(
                &mut n,
                &mut a,
                Time::from_ps(cut.as_ps() + 2_000_000_000_000),
            );
            n.clone_from(&saved_n);
            a.clone_from(&saved_a);
            assert_eq!(n, saved_n);
        }
        step_to(&mut n, &mut a, ms(650.0));
        deliver_at(
            &mut n,
            &mut a,
            ms(650.0),
            sta_tcp(47005, 7000, c_seq, s_seq, TCP_ACK, 0, None, &[]),
        );
        step_to(&mut n, &mut a, ms(1_700.0));
        deliver_at(
            &mut n,
            &mut a,
            ms(1_700.0),
            sta_tcp(47005, 7000, c_seq, s_seq, TCP_ACK, 8000, None, &[]),
        );
        step_to(&mut n, &mut a, ms(2_500.0));
        (a.seen, n)
    };
    let (want_seen, want_net) = run_persist(false, None);
    let (split_seen, split_net) = run_persist(true, None);
    assert_eq!(split_seen, want_seen);
    assert_eq!(split_net, want_net);
    for cut in [ms(599.0), ms(600.0), ms(601.0)] {
        let (rw_seen, rw_net) = run_persist(false, Some(cut));
        assert_eq!(rw_seen, want_seen, "rewind at {cut:?}");
        assert_eq!(rw_net, want_net, "rewind at {cut:?}");
    }
}

const SPLITS_PS: [u64; 3] = [1_000_000_000, 50_000_000_000, 137_000_000_000];

fn t_ms(ms_abs: u64) -> Time {
    Time::from_ps(ms_abs.saturating_mul(1_000_000_000))
}

fn ms_of(t: Time) -> u64 {
    t.as_ps() / 1_000_000_000
}

fn assert_near(got: Time, want_ms: u64, what: &str) {
    let slack = 20_000_000_000u64;
    let got_ps = got.as_ps();
    let want_ps = want_ms.saturating_mul(1_000_000_000);
    assert!(
        got_ps.abs_diff(want_ps) <= slack,
        "{what}: got {} ms ({got_ps} ps), want {want_ms} ms",
        ms_of(got)
    );
}

fn timeline(air: &Air) -> String {
    sent_tcp(air)
        .into_iter()
        .map(|(t, s)| {
            format!(
                "{}ms f={:02x} seq={} ack={} wnd={} n={}",
                ms_of(t),
                s.flags,
                s.seq,
                s.ack,
                s.window,
                s.payload.len()
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

struct Lab {
    net: Network,
    air: Air,
    split_ps: u64,
    rewind_ms: Option<u64>,
    rewound: bool,
    port: u16,
    sport: u16,
}

impl Lab {
    fn new(split_ps: u64, rewind_ms: Option<u64>) -> Lab {
        let mut lab = Lab {
            net: open_net(&[7000]),
            air: Air::new(Script::default()),
            split_ps,
            rewind_ms,
            rewound: false,
            port: 7000,
            sport: 47000,
        };
        lab.deliver_bytes(10, common::auth(0, 1));
        lab.deliver_bytes(11, common::assoc(common::SSID, None));
        lab.run_to(20);
        lab
    }

    fn advance(&mut self, until: Time) {
        if self.split_ps == 0 {
            run_step(&mut self.net, &mut self.air, until);
            return;
        }
        let mut cur = self.net.reached();
        while cur < until {
            let next = until.min(Time::from_ps(cur.as_ps().saturating_add(self.split_ps)));
            run_step(&mut self.net, &mut self.air, next);
            if next <= cur {
                break;
            }
            cur = next;
        }
    }

    fn run_to(&mut self, until_ms: u64) {
        let until = t_ms(until_ms);
        if let Some(cut) = self.rewind_ms {
            let cut_t = t_ms(cut);
            if !self.rewound && self.net.reached() < cut_t && cut_t <= until {
                self.advance(cut_t);
                let saved_net = self.net.clone();
                let saved_air = self.air.clone();
                let saved_seen = self.air.seen.clone();
                let ahead = Time::from_ps(cut_t.as_ps().saturating_add(2_000_000_000_000));
                self.advance(ahead);
                self.net.clone_from(&saved_net);
                self.air.clone_from(&saved_air);
                assert_eq!(
                    self.net, saved_net,
                    "clone_from did not restore the network"
                );
                assert_eq!(
                    self.air.seen, saved_seen,
                    "clone_from did not restore the air"
                );
                self.rewound = true;
            }
        }
        if self.net.reached() < until {
            self.advance(until);
        }
    }

    fn deliver_bytes(&mut self, at_ms: u64, mpdu: Vec<u8>) {
        self.run_to(at_ms);
        let at = t_ms(at_ms);
        let frame = common::from_station(at, &mpdu);
        let ack = self.net.hear(at, &frame, common::SIGNAL);
        self.net
            .take_rows(|r| self.air.seen.push(Seen::Row(r.json())));
        self.air.seen.push(Seen::Heard(at, ack));
    }

    fn deliver(&mut self, at_ms: u64, seq: u32, ack: u32, flags: u8, wnd: u16, payload: &[u8]) {
        let mpdu = sta_tcp(self.sport, self.port, seq, ack, flags, wnd, None, payload);
        self.deliver_bytes(at_ms, mpdu);
    }

    fn handshake(
        &mut self,
        sport: u16,
        isn: u32,
        wnd: u16,
        mss: Option<u16>,
        at_ms: u64,
    ) -> (TcpId, u32, u32) {
        self.sport = sport;
        let before = sent_tcp(&self.air).len();
        let syn = sta_tcp(sport, self.port, isn, 0, TCP_SYN, wnd, mss, &[]);
        self.deliver_bytes(at_ms, syn);
        self.run_to(at_ms + 4);
        let segs = sent_tcp(&self.air);
        assert!(
            segs.len() > before,
            "no SYN+ACK by {} ms: {}",
            at_ms + 4,
            timeline(&self.air)
        );
        let sa = segs[before].1.clone();
        assert_eq!(
            sa.flags & (TCP_SYN | TCP_ACK),
            TCP_SYN | TCP_ACK,
            "handshake reply was not SYN+ACK: {}",
            timeline(&self.air)
        );
        let srv = sa.seq.wrapping_add(1);
        let cli = isn.wrapping_add(1);
        self.deliver(at_ms + 4, cli, srv, TCP_ACK, wnd, &[]);
        let id = self
            .net
            .tcp_accept(self.port)
            .expect("handshake ACK accepts");
        (id, srv, cli)
    }
}

fn probes(air: &Air, probe_seq: u32) -> Vec<Time> {
    sent_tcp(air)
        .into_iter()
        .filter(|(_, s)| {
            s.payload.is_empty()
                && s.flags & (TCP_SYN | TCP_FIN | TCP_RST) == 0
                && s.seq == probe_seq
        })
        .map(|(t, _)| t)
        .collect()
}

fn payloads(air: &Air) -> Vec<(Time, Vec<u8>, u8)> {
    sent_tcp(air)
        .into_iter()
        .filter(|(_, s)| !s.payload.is_empty() || s.flags & TCP_FIN != 0)
        .map(|(t, s)| (t, s.payload, s.flags))
        .collect()
}

fn assert_same(got_seen: &[Seen], want_seen: &[Seen], got: &Network, want: &Network, label: &str) {
    if got_seen != want_seen || got != want {
        let at = got_seen
            .iter()
            .zip(want_seen.iter())
            .position(|(a, b)| a != b);
        panic!(
            "{label}: seen len {} vs {}, first diff {at:?}, network {}",
            got_seen.len(),
            want_seen.len(),
            if got == want { "matches" } else { "DIFFERS" }
        );
    }
}

fn prove(
    sport: u16,
    isn: u32,
    wnd: u16,
    mss: Option<u16>,
    cuts: &[u64],
    mut body: impl FnMut(&mut Lab, TcpId, u32, u32),
) {
    prove_lab(cuts, |lab| {
        let (id, srv, cli) = lab.handshake(sport, isn, wnd, mss, 30);
        body(lab, id, srv, cli);
    });
}

fn prove_lab(cuts: &[u64], mut body: impl FnMut(&mut Lab)) {
    let mut once = |split_ps: u64, rewind_ms: Option<u64>| {
        let mut lab = Lab::new(split_ps, rewind_ms);
        body(&mut lab);
        if rewind_ms.is_some() {
            assert!(lab.rewound, "rewind cut was never reached: {rewind_ms:?}");
        }
        (lab.air.seen, lab.net)
    };
    let (want_seen, want_net) = once(0, None);
    for step in SPLITS_PS {
        let (seen, net) = once(step, None);
        assert_same(
            &seen,
            &want_seen,
            &net,
            &want_net,
            &format!("split {step} ps"),
        );
    }
    for &cut in cuts {
        let (seen, net) = once(0, Some(cut));
        assert_same(
            &seen,
            &want_seen,
            &net,
            &want_net,
            &format!("rewind {cut} ms"),
        );
    }
}

fn ack_zero(lab: &mut Lab, at_ms: u64, cli: u32, srv: u32) {
    lab.deliver(at_ms, cli, srv, TCP_ACK, 0, &[]);
}

/// Probe fire times when the persist timer is armed at `arm_ms` and ACKs do not move it.
fn persist_fires(arm_ms: u64, until_ms: u64) -> Vec<u64> {
    let mut t = arm_ms + 500;
    let mut gap = 1_000u64;
    let mut out = Vec::new();
    while t <= until_ms {
        out.push(t);
        t += gap;
        gap = (gap * 2).min(4_000);
    }
    out
}

#[test]
fn tcp_ports_and_tls_leaf_certs_coexist_on_network_config() {
    let cfg = Config::new(common::SSID, BSSID, common::channel(), Security::Open)
        .unwrap()
        .with_tcp_port(7000)
        .unwrap()
        .with_tls_hosts(["lan.orbe.test"]);
    assert!(cfg.tls_certs().get("lan.orbe.test").is_some());
    assert_eq!(cfg.tls_certs().len(), 1);
    let mut net = Network::new(cfg);
    assert!(net.tls_certs().get("lan.orbe.test").is_some());
    let mut air = Air::new(Script::default());
    deliver_at(&mut net, &mut air, ms(10.0), common::auth(0, 1));
    deliver_at(
        &mut net,
        &mut air,
        ms(11.0),
        common::assoc(common::SSID, None),
    );
    deliver_at(
        &mut net,
        &mut air,
        ms(20.0),
        sta_tcp(47111, 7000, 1000, 0, TCP_SYN, 5760, Some(1436), &[]),
    );
    run_step(&mut net, &mut air, ms(24.0));
    assert!(
        sent_tcp(&air)
            .iter()
            .any(|(_, s)| s.flags & TCP_SYN != 0 && s.flags & TCP_ACK != 0),
        "TCP listen port was dropped when TLS hosts were configured: {}",
        timeline(&air)
    );
}

#[test]
fn answered_probes_for_three_minutes_then_fresh_rto() {
    // Minutes of answered zero-window probes must not drop the connection, probe gaps stay
    // at or under the 4 s cap, and the first byte after reopen is retransmitted at 500 ms.
    prove(
        47010,
        11_000,
        0,
        Some(1436),
        &[599, 60_000, 181_000],
        |lab, id, srv, cli| {
            lab.run_to(100);
            assert_eq!(
                lab.net
                    .tcp_write(t_ms(100), id, b"persist-minutes")
                    .unwrap(),
                15
            );
            let mut answered = 0usize;
            let mut cursor = 200u64;
            while cursor <= 180_000 {
                lab.run_to(cursor);
                let n = probes(&lab.air, srv.wrapping_sub(1)).len();
                if n > answered {
                    ack_zero(lab, cursor, cli, srv);
                    answered = n;
                }
                if cursor.is_multiple_of(30_000) {
                    assert!(
                        lab.net.tcp_is_open(id) && lab.net.tcp_peer(id).is_some(),
                        "answered zero-window probes dropped the connection at {cursor} ms (probes {n}): {}",
                        timeline(&lab.air)
                    );
                }
                cursor += 200;
            }
            let fired = probes(&lab.air, srv.wrapping_sub(1));
            assert!(
                fired.len() >= 40,
                "expected probes across 3 minutes, got {}: {}",
                fired.len(),
                timeline(&lab.air)
            );
            for w in fired.windows(2) {
                let gap = ms_of(w[1]).saturating_sub(ms_of(w[0]));
                assert!(
                    (400..4_200).contains(&gap),
                    "probe gap {gap} ms is outside 500 ms..4 s: {}",
                    timeline(&lab.air)
                );
            }
            let tail = ms_of(*fired.last().unwrap()).saturating_sub(ms_of(fired[fired.len() - 2]));
            assert!(
                (3_800..4_200).contains(&tail),
                "backoff never sat on the 4 s cap (last gap {tail} ms): {}",
                timeline(&lab.air)
            );
            assert!(
                payloads(&lab.air).is_empty(),
                "data left while the window stayed 0: {}",
                timeline(&lab.air)
            );
            lab.deliver(181_000, cli, srv, TCP_ACK, 8_000, &[]);
            lab.run_to(181_040);
            let sent = payloads(&lab.air);
            assert_eq!(
                sent.len(),
                1,
                "window update did not release the queued bytes: {}",
                timeline(&lab.air)
            );
            assert_eq!(sent[0].1, b"persist-minutes");
            assert_near(sent[0].0, 181_000, "release after 3 minutes of probes");
            lab.run_to(181_450);
            assert_eq!(
                payloads(&lab.air).len(),
                1,
                "retransmit fired before 500 ms: {}",
                timeline(&lab.air)
            );
            lab.run_to(181_530);
            let copies = payloads(&lab.air);
            assert_eq!(
                copies.len(),
                2,
                "lost segment after reopen was not retransmitted at 500 ms: {}",
                timeline(&lab.air)
            );
            assert_near(copies[1].0, 181_500, "fresh RTO after a long persist");
            assert_eq!(copies[1].1, b"persist-minutes");
            assert!(lab.net.tcp_is_open(id), "connection died on the fresh RTO");
        },
    );
}

#[test]
fn answer_after_six_probes_avoids_abort_then_six_misses_abort() {
    // The abort deadline is 4 s after the 6th probe. An ACK in that window must clear the
    // unanswered count. Six later misses still abort.
    prove(
        47011,
        12_000,
        0,
        Some(1436),
        &[15_590, 19_000, 19_600],
        |lab, id, srv, cli| {
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, b"six").unwrap();
            let fires = persist_fires(100, 15_600);
            assert_eq!(fires.len(), 6, "{fires:?}");
            lab.run_to(15_620);
            let got = probes(&lab.air, srv.wrapping_sub(1));
            assert_eq!(
                got.len(),
                6,
                "probes before the abort deadline: {}",
                timeline(&lab.air)
            );
            for (g, w) in got.iter().zip(&fires) {
                assert_near(*g, *w, "unanswered probe");
            }
            assert!(
                lab.net.tcp_is_open(id),
                "aborted on the 6th probe instead of after it went unanswered"
            );
            // unanswered is already 6; the abort would be at 19600. An ACK before that must clear it.
            ack_zero(lab, 19_000, cli, srv);
            lab.run_to(19_590);
            assert!(
                lab.net.tcp_is_open(id),
                "ACK after the 6th probe still aborted the connection: {}",
                timeline(&lab.air)
            );
            lab.run_to(19_620);
            let got = probes(&lab.air, srv.wrapping_sub(1));
            assert_eq!(
                got.len(),
                7,
                "expected another probe instead of an abort: {}",
                timeline(&lab.air)
            );
            assert_near(got[6], 19_600, "probe after the saved connection");
            assert!(lab.net.tcp_is_open(id));
            // Six misses from that probe: fires at 19600..39600; abort at 43600.
            lab.run_to(43_590);
            assert!(
                lab.net.tcp_is_open(id),
                "aborted before six new misses: {}",
                timeline(&lab.air)
            );
            lab.run_to(43_620);
            assert!(
                !lab.net.tcp_is_open(id) && lab.net.tcp_peer(id).is_none(),
                "six unanswered probes after a reset did not abort: {}",
                timeline(&lab.air)
            );
            let got = probes(&lab.air, srv.wrapping_sub(1));
            assert_eq!(
                got.len(),
                12,
                "probe count through the second abort: {}",
                timeline(&lab.air)
            );
        },
    );
}

#[test]
fn alternating_answers_stay_open_and_five_then_six() {
    prove(
        47012,
        13_000,
        0,
        Some(1436),
        &[1_200, 11_600, 32_000],
        |lab, id, srv, cli| {
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, b"alt").unwrap();
            let mut seen = 0usize;
            let mut acked = 0usize;
            let mut t = 200u64;
            while t <= 60_000 {
                lab.run_to(t);
                let n = probes(&lab.air, srv.wrapping_sub(1)).len();
                if n > seen {
                    if n % 2 == 1 {
                        ack_zero(lab, t, cli, srv);
                        acked = n;
                    }
                    seen = n;
                }
                t += 200;
            }
            if acked != seen {
                ack_zero(lab, t, cli, srv);
                t += 200;
            }
            lab.run_to(t);
            assert!(
                lab.net.tcp_is_open(id),
                "alternating answers dropped the connection: {}",
                timeline(&lab.air)
            );
            let base = probes(&lab.air, srv.wrapping_sub(1)).len();
            lab.run_to(t + 40_000);
            let extra = probes(&lab.air, srv.wrapping_sub(1)).len() - base;
            assert_eq!(
                extra,
                6,
                "after alternating answers, unanswered probes until abort were {extra}, not 6: {}",
                timeline(&lab.air)
            );
            assert!(
                !lab.net.tcp_is_open(id),
                "connection survived six consecutive misses"
            );
        },
    );
}

#[test]
fn five_answered_groups_then_six_misses_use_exact_schedule() {
    // Five misses, one answer, five misses, one answer, then six misses. Backoff stays put
    // across the answer; only the unanswered count resets.
    prove(
        47013,
        14_000,
        0,
        Some(1436),
        &[11_600, 31_600],
        |lab, id, srv, cli| {
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, b"groups").unwrap();
            ack_zero(lab, 12_000, cli, srv);
            ack_zero(lab, 32_000, cli, srv);
            lab.run_to(59_000);
            assert!(
                lab.net.tcp_is_open(id),
                "died inside an answered group: {}",
                timeline(&lab.air)
            );
            let got = probes(&lab.air, srv.wrapping_sub(1));
            let want = persist_fires(100, 55_600);
            assert_eq!(
                got.len(),
                want.len(),
                "probes {}\nwant {want:?}\n{}",
                got.len(),
                timeline(&lab.air)
            );
            for (g, w) in got.iter().zip(&want) {
                assert_near(*g, *w, "grouped persist probe");
            }
            lab.run_to(59_620);
            assert!(
                !lab.net.tcp_is_open(id),
                "sixth miss of the last group did not abort"
            );
            assert!(
                payloads(&lab.air).is_empty(),
                "data leaked during grouped probes"
            );
        },
    );
}

#[test]
fn window_opens_below_one_segment_then_closes() {
    // A 1-byte window is enough to send. Loss uses a fresh 500 ms RTO. Closing the window
    // again starts a fresh persist timer, not the exhausted retransmit count.
    prove(
        47014,
        15_000,
        0,
        Some(1436),
        &[600, 700, 1_300],
        |lab, id, srv, cli| {
            let data: Vec<u8> = (0..50).collect();
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, &data).unwrap();
            lab.run_to(590);
            assert!(
                probes(&lab.air, srv.wrapping_sub(1)).is_empty(),
                "probe before the timer"
            );
            lab.run_to(620);
            assert_eq!(probes(&lab.air, srv.wrapping_sub(1)).len(), 1);
            lab.deliver(700, cli, srv, TCP_ACK, 1, &[]);
            lab.run_to(730);
            let sent = payloads(&lab.air);
            assert_eq!(
                sent.len(),
                1,
                "1-byte window did not release a byte: {}",
                timeline(&lab.air)
            );
            assert_eq!(sent[0].1, &data[..1]);
            assert_near(sent[0].0, 700, "send on a 1-byte window");
            lab.run_to(1_180);
            assert_eq!(payloads(&lab.air).len(), 1, "retx earlier than 500 ms");
            lab.run_to(1_220);
            let sent = payloads(&lab.air);
            assert_eq!(
                sent.len(),
                2,
                "lost 1-byte segment was not retransmitted: {}",
                timeline(&lab.air)
            );
            assert_eq!(sent[1].1, &data[..1]);
            assert_near(sent[1].0, 1_200, "RTO after a tiny window");
            // Peer accepts the byte and slams the window shut. Remaining 49 bytes must persist.
            lab.deliver(1_300, cli, srv.wrapping_add(1), TCP_ACK, 0, &[]);
            lab.run_to(1_780);
            let p = probes(&lab.air, srv);
            assert!(
                p.is_empty(),
                "persist probe before the fresh 500 ms: {}",
                timeline(&lab.air)
            );
            lab.run_to(1_820);
            let p = probes(&lab.air, srv);
            assert_eq!(
                p.len(),
                1,
                "window close did not arm a fresh persist probe: {}",
                timeline(&lab.air)
            );
            assert_near(p[0], 1_800, "fresh persist after reopen-then-close");
            // Persist armed at the 1300 ms ACK. Six probes then abort at 20800 ms.
            lab.run_to(20_780);
            assert!(
                lab.net.tcp_is_open(id),
                "fresh persist inherited an exhausted counter: {}",
                timeline(&lab.air)
            );
            lab.run_to(20_830);
            assert!(
                !lab.net.tcp_is_open(id),
                "six fresh unanswered probes did not abort: {}",
                timeline(&lab.air)
            );
            let p = probes(&lab.air, srv);
            assert_eq!(
                p.len(),
                6,
                "probes after the window closed again: {}",
                timeline(&lab.air)
            );
        },
    );
}

#[test]
fn window_update_with_and_without_new_ack() {
    prove(
        47015,
        16_000,
        0,
        Some(1436),
        &[700, 900, 1_100],
        |lab, id, srv, cli| {
            let data: Vec<u8> = vec![0x11; 4_000];
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, &data).unwrap();
            // Pure window update: same ACK number, window 100 (below one MSS).
            lab.deliver(700, cli, srv, TCP_ACK, 100, &[]);
            lab.run_to(730);
            let sent = payloads(&lab.air);
            let n: usize = sent.iter().map(|(_, p, _)| p.len()).sum();
            assert_eq!(
                n,
                100,
                "pure window update released {n} bytes: {}",
                timeline(&lab.air)
            );
            assert!(
                sent.iter()
                    .all(|(_, p, f)| p.len() <= 100 && f & TCP_FIN == 0)
            );
            // New ACK of those 100 bytes AND a larger window. Cap is min(3000, 4*1436).
            lab.deliver(900, cli, srv.wrapping_add(100), TCP_ACK, 3_000, &[]);
            lab.run_to(940);
            let sent = payloads(&lab.air);
            let n: usize = sent.iter().map(|(_, p, _)| p.len()).sum();
            assert_eq!(
                n,
                100 + 3_000,
                "ACK plus a larger window released {n}: {}",
                timeline(&lab.air)
            );
            // New ACK and the window goes back to 0. The rest stays queued and a probe follows.
            lab.deliver(1_100, cli, srv.wrapping_add(3_100), TCP_ACK, 0, &[]);
            lab.run_to(1_140);
            let n2: usize = payloads(&lab.air).iter().map(|(_, p, _)| p.len()).sum();
            assert_eq!(
                n2,
                n,
                "window 0 on a new ACK sent more data: {}",
                timeline(&lab.air)
            );
            lab.run_to(1_620);
            let probe_seq = srv.wrapping_add(3_100).wrapping_sub(1);
            let p = probes(&lab.air, probe_seq);
            assert_eq!(
                p.len(),
                1,
                "no fresh probe after the window returned to 0: {}",
                timeline(&lab.air)
            );
            assert_near(p[0], 1_600, "probe after a window update that ACKed data");
            assert!(lab.net.tcp_is_open(id));
        },
    );
}

#[test]
fn lost_segment_after_reopen_gets_six_fresh_retransmits() {
    // Six answered probes must not consume the retransmit budget. After reopen, one send
    // plus six retransmissions, then the connection is gone.
    prove(
        47016,
        17_000,
        0,
        Some(1436),
        &[15_650, 16_000],
        |lab, id, srv, cli| {
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, b"reopen-loss").unwrap();
            for at in [650u64, 1_650, 3_650, 7_650, 11_650, 15_650] {
                ack_zero(lab, at, cli, srv);
            }
            lab.deliver(16_000, cli, srv, TCP_ACK, 8_000, &[]);
            let want = [16_000u64, 16_500, 17_500, 19_500, 23_500, 27_500, 31_500];
            lab.run_to(35_480);
            let copies: Vec<Time> = payloads(&lab.air).into_iter().map(|(t, _, _)| t).collect();
            assert_eq!(
                copies.len(),
                want.len(),
                "copies after reopen: {}",
                timeline(&lab.air)
            );
            for (g, w) in copies.iter().zip(&want) {
                assert_near(*g, *w, "post-reopen retransmission");
            }
            assert!(
                lab.net.tcp_is_open(id),
                "aborted before the 6th retransmission"
            );
            lab.run_to(35_530);
            assert!(
                !lab.net.tcp_is_open(id) && lab.net.tcp_peer(id).is_none(),
                "connection stayed up after 6 retransmissions: {}",
                timeline(&lab.air)
            );
        },
    );
}

#[test]
fn fin_behind_data_waits_until_the_window_opens() {
    prove(
        47017,
        18_000,
        0,
        Some(1436),
        &[600, 5_000, 21_000],
        |lab, id, srv, cli| {
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, b"abcdef").unwrap();
            lab.run_to(150);
            lab.net.tcp_close(t_ms(150), id).unwrap();
            let mut answered = 0usize;
            let mut cursor = 200u64;
            while cursor <= 20_000 {
                lab.run_to(cursor);
                let n = probes(&lab.air, srv.wrapping_sub(1)).len();
                if n > answered {
                    ack_zero(lab, cursor, cli, srv);
                    answered = n;
                }
                cursor += 200;
            }
            assert!(
                lab.net.tcp_is_open(id),
                "FIN queued behind data aborted while probes were answered: {}",
                timeline(&lab.air)
            );
            assert!(
                payloads(&lab.air).is_empty(),
                "FIN or data left while the window was 0: {}",
                timeline(&lab.air)
            );
            lab.deliver(21_000, cli, srv, TCP_ACK, 8_000, &[]);
            lab.run_to(21_040);
            let sent = payloads(&lab.air);
            assert_eq!(
                sent.len(),
                1,
                "expected data+FIN in one segment: {}",
                timeline(&lab.air)
            );
            assert_eq!(sent[0].1, b"abcdef");
            assert_ne!(
                sent[0].2 & TCP_FIN,
                0,
                "FIN was not sent when the window opened"
            );
            // Peer ACKs data and FIN -> FinWait2, no second FIN is emitted.
            lab.deliver(21_100, cli, srv.wrapping_add(7), TCP_ACK, 8_000, &[]);
            lab.run_to(21_140);
            assert!(lab.net.tcp_is_open(id), "FinWait2 dropped the connection");
            assert!(lab.net.tcp_peer(id).is_some());
            assert_eq!(
                payloads(&lab.air).len(),
                1,
                "second FIN emitted in FinWait2: {}",
                timeline(&lab.air)
            );
            // Peer FIN -> TIME-WAIT. Slot stays for 4 s. A duplicate FIN restarts it.
            lab.deliver(
                21_200,
                cli,
                srv.wrapping_add(7),
                TCP_FIN | TCP_ACK,
                8_000,
                &[],
            );
            lab.run_to(21_240);
            assert!(
                !lab.net.tcp_is_open(id),
                "TIME-WAIT still reports the connection active"
            );
            assert!(
                lab.net.tcp_peer(id).is_some(),
                "TIME-WAIT freed the slot immediately"
            );
            lab.deliver(
                22_200,
                cli,
                srv.wrapping_add(7),
                TCP_FIN | TCP_ACK,
                8_000,
                &[],
            );
            // Original TIME-WAIT would end at 25200. The duplicate at 22200 pushes that to 26200.
            lab.run_to(25_500);
            assert!(
                lab.net.tcp_peer(id).is_some(),
                "duplicate FIN did not restart TIME-WAIT: {}",
                timeline(&lab.air)
            );
            lab.run_to(26_250);
            assert!(
                lab.net.tcp_peer(id).is_none(),
                "TIME-WAIT lasted past 4 s from the duplicate FIN"
            );
        },
    );
}

#[test]
fn fin_only_on_a_zero_window_probes_until_the_window_opens() {
    // RFC 9293: a segment with LEN > 0 is not acceptable when the window is 0, and a sender
    // MUST keep probing a zero window (MUST-36) and MUST allow it to stay shut while the peer
    // answers (MUST-37). A FIN occupies one sequence number, so it has to wait.
    prove(
        47018,
        19_000,
        0,
        Some(1436),
        &[100, 10_000, 30_000],
        |lab, id, srv, cli| {
            lab.run_to(100);
            lab.net.tcp_close(t_ms(100), id).unwrap();
            // Peer answers like lwIP: ACK the next acceptable sequence, which does not include a
            // FIN sitting past a zero window, and advertise window 0.
            let mut cursor = 200u64;
            while cursor <= 30_000 {
                lab.run_to(cursor);
                ack_zero(lab, cursor, cli, srv);
                assert!(
                    lab.net.tcp_is_open(id),
                    "zero-window FIN gave up while the peer was answering at {cursor} ms: {}",
                    timeline(&lab.air)
                );
                cursor += 400;
            }
            let early = payloads(&lab.air);
            assert!(
                early
                    .iter()
                    .all(|(_, p, f)| p.is_empty() && f & TCP_FIN == 0),
                "FIN was transmitted into a zero window: {}",
                timeline(&lab.air)
            );
            assert!(
                probes(&lab.air, srv.wrapping_sub(1)).len() >= 8,
                "expected persist probes while FIN waited on window 0: {}",
                timeline(&lab.air)
            );
            // Opening the window to 1 releases the FIN on a fresh 500 ms RTO.
            lab.deliver(30_200, cli, srv, TCP_ACK, 1, &[]);
            lab.run_to(30_240);
            let sent = payloads(&lab.air);
            assert_eq!(
                sent.len(),
                1,
                "opening the window to 1 did not send the queued FIN: {}",
                timeline(&lab.air)
            );
            assert_ne!(sent[0].2 & TCP_FIN, 0);
            assert_near(sent[0].0, 30_200, "FIN sent when window opened to 1");
            // Leave the FIN unacked across 500 ms to confirm a fresh RTO, then ACK it.
            lab.run_to(30_730);
            let fins: Vec<Time> = payloads(&lab.air)
                .into_iter()
                .filter(|(_, _, f)| f & TCP_FIN != 0)
                .map(|(t, _, _)| t)
                .collect();
            assert_eq!(
                fins.len(),
                2,
                "lost FIN after zero-window persist did not retransmit at 500 ms: {}",
                timeline(&lab.air)
            );
            assert_near(fins[1], 30_700, "fresh RTO on deferred FIN");
            lab.deliver(30_800, cli, srv.wrapping_add(1), TCP_ACK, 1, &[]);
            lab.run_to(31_000);
            assert!(
                lab.net.tcp_peer(id).is_some(),
                "ACK of the FIN removed the connection before the peer's FIN: {}",
                timeline(&lab.air)
            );
            lab.run_to(34_500);
            let fins = payloads(&lab.air)
                .into_iter()
                .filter(|(_, _, f)| f & TCP_FIN != 0)
                .count();
            assert_eq!(
                fins,
                2,
                "FIN was retransmitted after it was ACKed: {}",
                timeline(&lab.air)
            );
        },
    );
}

#[test]
fn fin_only_zero_window_dead_peer_aborts() {
    prove(
        47019,
        20_000,
        0,
        Some(1436),
        &[600, 19_000],
        |lab, id, srv, _cli| {
            lab.run_to(100);
            lab.net.tcp_close(t_ms(100), id).unwrap();
            lab.run_to(19_580);
            assert!(
                lab.net.tcp_is_open(id),
                "aborted before 6 unanswered FIN persist probes: {}",
                timeline(&lab.air)
            );
            let got = probes(&lab.air, srv.wrapping_sub(1));
            let want = persist_fires(100, 15_600);
            assert_eq!(
                got.len(),
                want.len(),
                "expected 6 zero-window probes for pending FIN: {}",
                timeline(&lab.air)
            );
            for (g, w) in got.iter().zip(&want) {
                assert_near(*g, *w, "dead-peer FIN persist probe");
            }
            assert!(
                payloads(&lab.air).is_empty(),
                "FIN left into a zero window: {}",
                timeline(&lab.air)
            );
            lab.run_to(25_000);
            assert!(
                !lab.net.tcp_is_open(id) && lab.net.tcp_peer(id).is_none(),
                "a dead peer with a queued FIN on a zero window left the connection up: {}",
                timeline(&lab.air)
            );
        },
    );
}

#[test]
fn fin_piggybacked_on_a_segment_that_exactly_fills_the_window() {
    // Window equals the queued data. A FIN on that segment is one sequence past the window, so
    // the data leaves without FIN and the FIN waits on persist until the window opens.
    prove(
        47020,
        21_000,
        0,
        Some(1436),
        &[700, 5_000],
        |lab, id, srv, cli| {
            lab.run_to(100);
            lab.net
                .tcp_write(t_ms(100), id, b"0123456789abcdef")
                .unwrap(); // 16 bytes
            lab.run_to(150);
            lab.net.tcp_close(t_ms(150), id).unwrap();
            lab.deliver(700, cli, srv, TCP_ACK, 16, &[]);
            lab.run_to(740);
            let sent = payloads(&lab.air);
            assert_eq!(
                sent.len(),
                1,
                "expected one segment: {}",
                timeline(&lab.air)
            );
            assert_eq!(sent[0].1, b"0123456789abcdef");
            assert_eq!(
                sent[0].2 & TCP_FIN,
                0,
                "FIN must not piggyback on a segment that fills the window: {}",
                timeline(&lab.air)
            );
            // Strict peer: accept 16 data bytes, advertise 0, and keep answering probes.
            let mut cursor = 800u64;
            while cursor <= 25_000 {
                lab.run_to(cursor);
                lab.deliver(cursor, cli, srv.wrapping_add(16), TCP_ACK, 0, &[]);
                assert!(
                    lab.net.tcp_peer(id).is_some(),
                    "peer ACKed the data and kept answering, connection dropped at {cursor}: {}",
                    timeline(&lab.air)
                );
                cursor += 500;
            }
            assert!(
                payloads(&lab.air).iter().all(|(_, _, f)| f & TCP_FIN == 0),
                "deferred FIN left while window stayed 0: {}",
                timeline(&lab.air)
            );
            assert!(
                !probes(&lab.air, srv.wrapping_add(15)).is_empty(),
                "expected persist probes for deferred FIN: {}",
                timeline(&lab.air)
            );
            lab.deliver(25_200, cli, srv.wrapping_add(16), TCP_ACK, 1, &[]);
            lab.run_to(29_000);
            let fins: Vec<Time> = payloads(&lab.air)
                .into_iter()
                .filter(|(_, _, f)| f & TCP_FIN != 0)
                .map(|(t, _, _)| t)
                .collect();
            let want_fins = [25_200u64, 25_700, 26_700, 28_700];
            assert_eq!(
                fins.len(),
                want_fins.len(),
                "deferred FIN send and fresh RTO retransmits: {}",
                timeline(&lab.air)
            );
            for (g, w) in fins.iter().zip(&want_fins) {
                assert_near(*g, *w, "deferred FIN transmit/RTO");
            }
            // The FIN must still be delivered and, once ACKed, stay delivered.
            lab.deliver(29_100, cli, srv.wrapping_add(17), TCP_ACK, 1, &[]);
            lab.run_to(33_000);
            assert!(
                lab.net.tcp_peer(id).is_some(),
                "ACK of the deferred FIN dropped the connection: {}",
                timeline(&lab.air)
            );
            let fins_after = payloads(&lab.air)
                .into_iter()
                .filter(|(_, _, f)| f & TCP_FIN != 0)
                .count();
            assert_eq!(
                fins_after,
                want_fins.len(),
                "deferred FIN retransmitted after ACK: {}",
                timeline(&lab.air)
            );
        },
    );
}

#[test]
fn abort_and_close_during_persist() {
    prove(
        47021,
        22_000,
        0,
        Some(1436),
        &[600, 750],
        |lab, id, srv, cli| {
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, b"abort-me").unwrap();
            lab.run_to(700);
            assert_eq!(probes(&lab.air, srv.wrapping_sub(1)).len(), 1);
            let before = sent_tcp(&lab.air).len();
            lab.run_to(750);
            lab.net.tcp_abort(t_ms(750), id).unwrap();
            lab.run_to(780);
            let rst = &sent_tcp(&lab.air)[before];
            assert_eq!(
                rst.1.flags,
                TCP_RST | TCP_ACK,
                "abort during persist: {}",
                timeline(&lab.air)
            );
            assert_eq!(rst.1.seq, srv);
            assert!(!lab.net.tcp_is_open(id) && lab.net.tcp_peer(id).is_none());
            lab.run_to(10_000);
            let later = sent_tcp(&lab.air).len();
            // A late ACK draws a RST and no probe.
            lab.deliver(10_050, cli, srv, TCP_ACK, 8_000, &[]);
            lab.run_to(10_080);
            let follow = &sent_tcp(&lab.air)[later];
            assert_eq!(
                follow.1.flags & TCP_RST,
                TCP_RST,
                "late ACK after abort: {}",
                timeline(&lab.air)
            );
            assert!(
                sent_tcp(&lab.air)
                    .iter()
                    .skip(before + 1)
                    .all(|(_, s)| s.flags & TCP_RST != 0),
                "persist continued after abort: {}",
                timeline(&lab.air)
            );
        },
    );
}

#[test]
fn normal_window_loss_sends_once_and_retransmits_six_times() {
    prove(
        47022,
        23_000,
        8_000,
        Some(1436),
        &[100, 600, 15_600],
        |lab, id, srv, cli| {
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, b"retransmit-me").unwrap();
            let want = [100u64, 600, 1_600, 3_600, 7_600, 11_600, 15_600];
            lab.run_to(19_580);
            let copies: Vec<Time> = payloads(&lab.air)
                .into_iter()
                .map(|(t, p, _)| {
                    assert_eq!(p, b"retransmit-me");
                    t
                })
                .collect();
            assert_eq!(
                copies.len(),
                7,
                "normal-window transmissions: {}",
                timeline(&lab.air)
            );
            for (g, w) in copies.iter().zip(&want) {
                assert_near(*g, *w, "normal-window RTO");
            }
            assert!(
                lab.net.tcp_is_open(id),
                "closed before the 6th retransmission"
            );
            lab.run_to(19_630);
            assert!(
                !lab.net.tcp_is_open(id),
                "still open after 6 retransmissions"
            );
            let before = sent_tcp(&lab.air).len();
            lab.deliver(20_000, cli, srv, TCP_ACK, 8_000, b"late");
            lab.run_to(20_030);
            let rst = &sent_tcp(&lab.air)[before];
            assert_eq!(
                rst.1.flags & TCP_RST,
                TCP_RST,
                "closed connection did not RST: {}",
                timeline(&lab.air)
            );
        },
    );
}

#[test]
fn handshake_edges_ooo_overlap_and_sequence_wrap() {
    prove(
        47023,
        u32::MAX - 8,
        8_000,
        Some(1436),
        &[40, 80],
        |lab, id, srv, cli| {
            assert_eq!(cli, u32::MAX - 7);
            // Overlap across the wrap: AB at MAX-7, then CDEF from MAX-5, then an overlap.
            lab.deliver(50, cli, srv, TCP_PSH | TCP_ACK, 8_000, b"AB");
            lab.run_to(55);
            let cli2 = cli.wrapping_add(2);
            lab.deliver(60, cli2, srv, TCP_PSH | TCP_ACK, 8_000, b"CDEF");
            lab.run_to(65);
            // Resend starting at the 'D' (seq wraps through 0) plus two new bytes.
            let d_seq = cli2.wrapping_add(2);
            lab.deliver(70, d_seq, srv, TCP_PSH | TCP_ACK, 8_000, b"EFGH");
            lab.run_to(75);
            // A hole is not delivered.
            lab.deliver(
                80,
                cli.wrapping_add(20),
                srv,
                TCP_PSH | TCP_ACK,
                8_000,
                b"ZZZZ",
            );
            lab.run_to(85);
            let got = lab.net.tcp_read(t_ms(90), id).unwrap();
            assert_eq!(got, b"ABCDEFGH", "overlap/ooo across the wrap: {got:?}");

            // Duplicate SYN in ESTABLISHED is a challenge ACK, not a new connection.
            let before = sent_tcp(&lab.air).len();
            let syn = sta_tcp(lab.sport, lab.port, 50, 0, TCP_SYN, 8_000, Some(1436), &[]);
            lab.deliver_bytes(100, syn);
            lab.run_to(110);
            assert!(
                lab.net.tcp_accept(lab.port).is_none(),
                "duplicate SYN accepted a second connection"
            );
            let challenge = &sent_tcp(&lab.air)[before];
            assert_eq!(
                challenge.1.flags,
                TCP_ACK,
                "duplicate SYN was not challenged: {}",
                timeline(&lab.air)
            );
            assert!(lab.net.tcp_is_open(id));

            // RST outside the window does nothing. RST inside it removes the connection.
            lab.deliver(120, cli.wrapping_add(9_000), srv, TCP_RST | TCP_ACK, 0, &[]);
            lab.run_to(125);
            assert!(
                lab.net.tcp_is_open(id),
                "out-of-window RST aborted the connection"
            );
            let rcv_nxt = cli.wrapping_add(8); // ABCDEFGH
            lab.deliver(130, rcv_nxt, srv, TCP_RST, 0, &[]);
            lab.run_to(135);
            assert!(
                !lab.net.tcp_is_open(id) && lab.net.tcp_peer(id).is_none(),
                "in-window RST left the connection up"
            );
        },
    );
}

#[test]
fn peer_mss_zero_two_hundred_and_nine_thousand() {
    for (sport, mss, seg) in [
        (47030u16, Some(0u16), 536usize),
        (47031, Some(200), 200),
        (47032, Some(9000), 1436),
    ] {
        prove(
            sport,
            30_000 + u32::from(sport),
            65_535,
            mss,
            &[40, 50, 60],
            |lab, id, srv, cli| {
                lab.run_to(40);
                let big = vec![0x5a; 10_000];
                lab.net.tcp_write(t_ms(40), id, &big).unwrap();
                lab.run_to(50);
                let lens: Vec<usize> = payloads(&lab.air)
                    .into_iter()
                    .map(|(_, p, _)| p.len())
                    .collect();
                let cap = 4 * seg;
                assert_eq!(
                    lens.len(),
                    4,
                    "mss {mss:?} burst {lens:?} timeline {}",
                    timeline(&lab.air)
                );
                assert!(
                    lens.iter().all(|n| *n == seg),
                    "mss {mss:?} segment lens {lens:?}, want {seg}"
                );
                assert_eq!(lens.iter().sum::<usize>(), cap);
                // ACK the burst; a window smaller than 4*MSS caps the next flight.
                lab.deliver(
                    60,
                    cli,
                    srv.wrapping_add(cap as u32),
                    TCP_ACK,
                    (seg as u16) + (seg as u16) / 2,
                    &[],
                );
                lab.run_to(70);
                let more: Vec<usize> = payloads(&lab.air)
                    .into_iter()
                    .skip(4)
                    .map(|(_, p, _)| p.len())
                    .collect();
                let wnd = seg + seg / 2;
                let got: usize = more.iter().sum();
                assert_eq!(got, wnd, "mss {mss:?} small window sent {more:?}");
            },
        );
    }
}

#[test]
fn mss_zero_window_then_open_uses_default_mss() {
    prove(
        47033,
        31_000,
        0,
        Some(0),
        &[600, 700],
        |lab, id, srv, cli| {
            lab.run_to(100);
            let big = vec![0x22; 3_000];
            lab.net.tcp_write(t_ms(100), id, &big).unwrap();
            ack_zero(lab, 650, cli, srv);
            assert!(
                payloads(&lab.air).is_empty(),
                "MSS 0 sent data into a zero window"
            );
            lab.deliver(700, cli, srv, TCP_ACK, 65_535, &[]);
            lab.run_to(730);
            let lens: Vec<usize> = payloads(&lab.air)
                .into_iter()
                .map(|(_, p, _)| p.len())
                .collect();
            assert_eq!(
                lens,
                vec![536, 536, 536, 536],
                "MSS 0 did not fall back to 536: {lens:?}"
            );
        },
    );
}

#[test]
fn simultaneous_close_reaches_time_wait() {
    prove(
        47040,
        32_000,
        8_000,
        Some(1436),
        &[200, 300],
        |lab, id, srv, cli| {
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, b"hi").unwrap();
            lab.run_to(120);
            lab.deliver(150, cli, srv.wrapping_add(2), TCP_ACK, 8_000, &[]);
            lab.run_to(160);
            lab.net.tcp_close(t_ms(180), id).unwrap();
            lab.run_to(190);
            // Peer FIN that does not ACK ours -> CLOSING, then the ACK moves us to TIME-WAIT.
            lab.deliver(220, cli, srv.wrapping_add(2), TCP_FIN | TCP_ACK, 8_000, &[]);
            lab.run_to(230);
            assert!(lab.net.tcp_peer_closed(id), "simultaneous FIN was ignored");
            assert!(lab.net.tcp_peer(id).is_some());
            lab.deliver(
                260,
                cli.wrapping_add(1),
                srv.wrapping_add(3),
                TCP_ACK,
                8_000,
                &[],
            );
            lab.run_to(280);
            assert!(
                !lab.net.tcp_is_open(id) && lab.net.tcp_peer(id).is_some(),
                "CLOSING did not enter TIME-WAIT"
            );
            lab.run_to(4_240);
            assert!(lab.net.tcp_peer(id).is_some(), "TIME-WAIT ended early");
            lab.run_to(4_280);
            assert!(lab.net.tcp_peer(id).is_none(), "TIME-WAIT lasted past 4 s");
        },
    );
}

#[test]
fn rst_in_each_state() {
    prove_lab(&[36, 610, 8_230, 8_650], |lab| {
        // SYN-RECEIVED, before the handshake ACK.
        let syn = sta_tcp(47050, 7000, 100, 0, TCP_SYN, 8_000, Some(1436), &[]);
        lab.deliver_bytes(30, syn);
        lab.run_to(34);
        lab.sport = 47050;
        lab.deliver(36, 101, 0, TCP_RST, 0, &[]);
        lab.run_to(40);
        assert!(
            lab.net.tcp_accept(7000).is_none(),
            "RST in SYN-RECEIVED still accepted"
        );

        // ESTABLISHED.
        let (id, srv, cli) = lab.handshake(47051, 200, 8_000, Some(1436), 50);
        lab.deliver(60, cli, srv, TCP_RST | TCP_ACK, 0, &[]);
        assert!(lab.net.tcp_peer(id).is_none(), "RST in ESTABLISHED");

        // Persist.
        let (id, srv, cli) = lab.handshake(47052, 300, 0, Some(1436), 70);
        lab.run_to(80);
        lab.net.tcp_write(t_ms(80), id, b"p").unwrap();
        lab.run_to(600);
        assert!(
            !probes(&lab.air, srv.wrapping_sub(1)).is_empty(),
            "no probe before RST"
        );
        lab.deliver(610, cli, srv, TCP_RST, 0, &[]);
        lab.run_to(5_000);
        assert!(lab.net.tcp_peer(id).is_none(), "RST during persist");
        let after = probes(&lab.air, srv.wrapping_sub(1)).len();
        lab.run_to(8_000);
        assert_eq!(
            probes(&lab.air, srv.wrapping_sub(1)).len(),
            after,
            "probes continued after RST"
        );

        // CLOSE-WAIT: peer FIN, then RST.
        let (id, srv, cli) = lab.handshake(47053, 400, 8_000, Some(1436), 8_100);
        lab.deliver(8_110, cli, srv, TCP_FIN | TCP_ACK, 8_000, &[]);
        lab.run_to(8_120);
        assert!(
            lab.net.tcp_peer_closed(id) && lab.net.tcp_is_open(id),
            "did not enter CLOSE-WAIT"
        );
        lab.deliver(8_130, cli.wrapping_add(1), srv, TCP_RST, 0, &[]);
        assert!(lab.net.tcp_peer(id).is_none(), "RST in CLOSE-WAIT");

        // FIN-WAIT-1.
        let (id, srv, cli) = lab.handshake(47054, 500, 8_000, Some(1436), 8_200);
        lab.run_to(8_210);
        lab.net.tcp_close(t_ms(8_210), id).unwrap();
        lab.run_to(8_220);
        lab.deliver(8_230, cli, srv, TCP_RST, 0, &[]);
        assert!(lab.net.tcp_peer(id).is_none(), "RST in FIN-WAIT-1");

        // FIN-WAIT-2.
        let (id, srv, cli) = lab.handshake(47055, 600, 8_000, Some(1436), 8_300);
        lab.run_to(8_310);
        lab.net.tcp_close(t_ms(8_310), id).unwrap();
        lab.run_to(8_320);
        lab.deliver(8_330, cli, srv.wrapping_add(1), TCP_ACK, 8_000, &[]);
        lab.run_to(8_340);
        assert!(lab.net.tcp_is_open(id), "expected FIN-WAIT-2");
        lab.deliver(8_350, cli, srv.wrapping_add(1), TCP_RST, 0, &[]);
        assert!(lab.net.tcp_peer(id).is_none(), "RST in FIN-WAIT-2");

        // CLOSING.
        let (id, srv, cli) = lab.handshake(47056, 700, 8_000, Some(1436), 8_400);
        lab.run_to(8_410);
        lab.net.tcp_close(t_ms(8_410), id).unwrap();
        lab.run_to(8_420);
        lab.deliver(8_430, cli, srv, TCP_FIN | TCP_ACK, 8_000, &[]);
        lab.run_to(8_440);
        assert!(
            lab.net.tcp_peer_closed(id) && lab.net.tcp_peer(id).is_some(),
            "expected CLOSING"
        );
        lab.deliver(8_450, cli.wrapping_add(1), srv, TCP_RST, 0, &[]);
        assert!(lab.net.tcp_peer(id).is_none(), "RST in CLOSING");

        // LAST-ACK.
        let (id, srv, cli) = lab.handshake(47057, 800, 8_000, Some(1436), 8_500);
        lab.deliver(8_510, cli, srv, TCP_FIN | TCP_ACK, 8_000, &[]);
        lab.run_to(8_520);
        lab.net.tcp_close(t_ms(8_520), id).unwrap();
        lab.run_to(8_530);
        lab.deliver(8_540, cli.wrapping_add(1), srv, TCP_RST, 0, &[]);
        assert!(lab.net.tcp_peer(id).is_none(), "RST in LAST-ACK");

        // TIME-WAIT.
        let (id, srv, cli) = lab.handshake(47058, 900, 8_000, Some(1436), 8_600);
        lab.run_to(8_610);
        lab.net.tcp_close(t_ms(8_610), id).unwrap();
        lab.run_to(8_620);
        lab.deliver(
            8_630,
            cli,
            srv.wrapping_add(1),
            TCP_FIN | TCP_ACK,
            8_000,
            &[],
        );
        lab.run_to(8_640);
        assert!(
            lab.net.tcp_peer(id).is_some() && !lab.net.tcp_is_open(id),
            "expected TIME-WAIT"
        );
        lab.deliver(
            8_650,
            cli.wrapping_add(1),
            srv.wrapping_add(1),
            TCP_RST,
            0,
            &[],
        );
        assert!(lab.net.tcp_peer(id).is_none(), "RST in TIME-WAIT");
    });
}

#[test]
fn time_wait_reuse_and_connection_limit() {
    prove_lab(&[50, 70, 300], |lab| {
        let (id, srv, cli) = lab.handshake(47060, 1_000, 8_000, Some(1436), 30);
        lab.run_to(40);
        lab.net.tcp_close(t_ms(40), id).unwrap();
        lab.run_to(45);
        lab.deliver(50, cli, srv.wrapping_add(1), TCP_FIN | TCP_ACK, 8_000, &[]);
        lab.run_to(55);
        assert!(lab.net.tcp_peer(id).is_some() && !lab.net.tcp_is_open(id));
        let rcv_nxt = cli.wrapping_add(1);
        // SYN that is not newer than rcv_nxt does not reopen the 4-tuple.
        let syn = sta_tcp(47060, 7000, rcv_nxt, 0, TCP_SYN, 8_000, Some(1436), &[]);
        lab.deliver_bytes(60, syn);
        lab.run_to(64);
        assert!(
            lab.net.tcp_accept(7000).is_none(),
            "non-newer SYN reused TIME-WAIT"
        );
        assert!(
            lab.net.tcp_peer(id).is_some(),
            "challenge path dropped TIME-WAIT"
        );
        // A newer ISN reopens it.
        let syn = sta_tcp(
            47060,
            7000,
            rcv_nxt.wrapping_add(10),
            0,
            TCP_SYN,
            8_000,
            Some(1436),
            &[],
        );
        lab.deliver_bytes(70, syn);
        lab.run_to(74);
        let sa = sent_tcp(&lab.air).last().unwrap().1.clone();
        assert_eq!(
            sa.flags & (TCP_SYN | TCP_ACK),
            TCP_SYN | TCP_ACK,
            "newer SYN was not accepted: {}",
            timeline(&lab.air)
        );
        let srv2 = sa.seq.wrapping_add(1);
        let cli2 = rcv_nxt.wrapping_add(11);
        lab.deliver(76, cli2, srv2, TCP_ACK, 8_000, &[]);
        let id2 = lab.net.tcp_accept(7000).expect("TIME-WAIT reuse");
        assert!(lab.net.tcp_is_open(id2));
        assert!(
            lab.net.tcp_peer(id).is_none(),
            "old TIME-WAIT survived reuse"
        );

        // Fill the table: 15 more established connections plus this one is 16. The next SYN
        // with no TIME-WAIT slot to reclaim is refused.
        for n in 0..15u16 {
            let sport = 47100 + n;
            let at = 100 + u64::from(n) * 10;
            let (cid, _, _) = lab.handshake(sport, 2_000 + u32::from(n), 8_000, Some(1436), at);
            assert!(lab.net.tcp_is_open(cid));
        }
        let syn = sta_tcp(47200, 7000, 9_000, 0, TCP_SYN, 8_000, Some(1436), &[]);
        let before = sent_tcp(&lab.air).len();
        lab.deliver_bytes(300, syn);
        lab.run_to(304);
        let rst = &sent_tcp(&lab.air)[before];
        assert_eq!(
            rst.1.flags,
            TCP_RST | TCP_ACK,
            "17th connection was not refused: {}",
            timeline(&lab.air)
        );
        assert!(
            lab.net.tcp_is_open(id2),
            "refusal disturbed an open connection"
        );
    });
}

#[test]
fn duplicate_ack_may_shrink_the_send_window() {
    // RFC 9293 3.10.7.4: SND.WL1 == SEG.SEQ and SND.WL2 == SEG.ACK still updates SND.WND,
    // so a duplicate ACK can shrink the window to 0. Queued bytes stay put, and a probe
    // follows once nothing is in flight.
    prove(
        47070,
        33_000,
        8_000,
        Some(1436),
        &[150],
        |lab, id, srv, cli| {
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, b"abcdefghij").unwrap();
            lab.run_to(110);
            lab.deliver(120, cli, srv, TCP_ACK, 0, &[]);
            lab.run_to(130);
            lab.net.tcp_write(t_ms(130), id, b"KLMNO").unwrap();
            lab.run_to(140);
            let sent: Vec<Vec<u8>> = payloads(&lab.air).into_iter().map(|(_, p, _)| p).collect();
            assert_eq!(
                sent,
                vec![b"abcdefghij".to_vec()],
                "duplicate ACK did not shrink the window: {}",
                timeline(&lab.air)
            );
            lab.deliver(150, cli, srv.wrapping_add(10), TCP_ACK, 0, &[]);
            lab.run_to(200);
            let sent: Vec<Vec<u8>> = payloads(&lab.air).into_iter().map(|(_, p, _)| p).collect();
            assert_eq!(
                sent,
                vec![b"abcdefghij".to_vec()],
                "data left after the window shrank: {}",
                timeline(&lab.air)
            );
            lab.run_to(680);
            let probe_seq = srv.wrapping_add(10).wrapping_sub(1);
            assert_eq!(
                probes(&lab.air, probe_seq).len(),
                1,
                "no probe after the shrink: {}",
                timeline(&lab.air)
            );
        },
    );
}

#[test]
fn pure_window_update_sends_within_a_millisecond_and_a_lost_one_waits_for_the_probe() {
    prove(
        47095,
        45_000,
        0,
        Some(1436),
        &[100, 400],
        |lab, id, srv, cli| {
            let data = b"immediate-window";
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, data).unwrap();
            lab.run_to(200);
            assert!(
                payloads(&lab.air).is_empty(),
                "data left into a zero window: {}",
                timeline(&lab.air)
            );
            lab.deliver(400, cli, srv, TCP_ACK, 8_000, &[]);
            lab.run_to(401);
            let sent = payloads(&lab.air);
            assert_eq!(
                sent.len(),
                1,
                "pure window update released nothing: {}",
                timeline(&lab.air)
            );
            assert_eq!(sent[0].1, data);
            assert!(
                ms_of(sent[0].0).abs_diff(400) <= 1,
                "pure window update sent at {} ms",
                ms_of(sent[0].0)
            );
        },
    );
    prove(
        47096,
        46_000,
        0,
        Some(1436),
        &[100, 650],
        |lab, id, srv, cli| {
            let data = b"lost-window-update";
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, data).unwrap();
            // The update at 400 ms is lost. The probe armed with the write is the next news.
            lab.run_to(620);
            assert!(
                payloads(&lab.air).is_empty(),
                "lost update still released data: {}",
                timeline(&lab.air)
            );
            let fired = probes(&lab.air, srv.wrapping_sub(1));
            assert_eq!(
                fired.len(),
                1,
                "persist probe did not fire: {}",
                timeline(&lab.air)
            );
            assert_near(fired[0], 600, "first probe");
            lab.deliver(650, cli, srv, TCP_ACK, 8_000, &[]);
            lab.run_to(651);
            let sent = payloads(&lab.air);
            assert_eq!(
                sent.len(),
                1,
                "the probe's window did not release the bytes: {}",
                timeline(&lab.air)
            );
            assert_eq!(sent[0].1, data);
            assert!(
                ms_of(sent[0].0).abs_diff(650) <= 1,
                "probe answer sent at {} ms",
                ms_of(sent[0].0)
            );
        },
    );
}

#[test]
fn duplicate_ack_retracts_to_zero_and_probing_continues() {
    // The peer accepts the first segment, reopens with a pure window update, then retracts
    // to 0 on a duplicate ACK and answers every copy. That is a zero-window probe, not six
    // retransmissions and an abort. The accepted prefix is not sent again. Reopening sends
    // the tail once, within 1 ms.
    prove(
        47097,
        47_000,
        8_000,
        Some(1436),
        &[210, 800],
        |lab, id, srv, cli| {
            let data: Vec<u8> = (0..1_600).map(|i| (i % 251) as u8).collect();
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, &data).unwrap();
            lab.net.tcp_close(t_ms(100), id).unwrap();
            lab.run_to(110);
            let acked = 1_436u32;
            lab.deliver(120, cli, srv.wrapping_add(acked), TCP_ACK, 0, &[]);
            lab.run_to(180);
            let mid = sent_tcp(&lab.air).len();
            lab.deliver(200, cli, srv.wrapping_add(acked), TCP_ACK, 8_000, &[]);
            lab.run_to(201);
            let resent: Vec<_> = sent_tcp(&lab.air)[mid..]
                .iter()
                .filter(|(_, s)| !s.payload.is_empty() || s.flags & TCP_FIN != 0)
                .cloned()
                .collect();
            assert!(
                !resent.is_empty(),
                "window update sent nothing: {}",
                timeline(&lab.air)
            );
            assert!(
                resent.iter().all(|(t, _)| ms_of(*t).abs_diff(200) <= 1),
                "window update did not send within 1 ms: {}",
                timeline(&lab.air)
            );
            lab.deliver(210, cli, srv.wrapping_add(acked), TCP_ACK, 0, &[]);
            let mut seen = sent_tcp(&lab.air).len();
            let mut cursor = 400u64;
            while cursor <= 21_000 {
                lab.run_to(cursor);
                let n = sent_tcp(&lab.air).len();
                if n > seen {
                    lab.deliver(cursor, cli, srv.wrapping_add(acked), TCP_ACK, 0, &[]);
                    seen = sent_tcp(&lab.air).len();
                }
                assert!(
                    lab.net.tcp_is_open(id) && lab.net.tcp_peer(id).is_some(),
                    "aborted at {cursor} ms while the peer answered the retracted window: {}",
                    timeline(&lab.air)
                );
                cursor += 200;
            }
            for (t, seg) in sent_tcp(&lab.air) {
                if seg.payload.is_empty() {
                    continue;
                }
                let off = seg.seq.wrapping_sub(srv) as usize;
                assert!(
                    off + seg.payload.len() <= data.len(),
                    "segment at {off} runs past the stream"
                );
                assert_eq!(&seg.payload[..], &data[off..off + seg.payload.len()]);
                assert!(
                    ms_of(t) <= 150 || off >= acked as usize,
                    "resent accepted bytes at offset {off} ({} ms)",
                    ms_of(t)
                );
            }
            let times: Vec<u64> = sent_tcp(&lab.air)
                .into_iter()
                .filter(|(_, s)| !s.payload.is_empty() && s.seq.wrapping_sub(srv) >= acked)
                .map(|(t, _)| ms_of(t))
                .filter(|t| *t >= 200)
                .collect();
            let gaps: Vec<u64> = times.windows(2).map(|w| w[1] - w[0]).collect();
            assert!(
                gaps.iter().any(|gap| (3_800..4_200).contains(gap)),
                "probe backoff never reached the 4 s cap: {gaps:?}"
            );
            let before = sent_tcp(&lab.air).len();
            lab.deliver(21_200, cli, srv.wrapping_add(acked), TCP_ACK, 8_000, &[]);
            lab.run_to(21_201);
            let tail: Vec<_> = sent_tcp(&lab.air)[before..]
                .iter()
                .filter(|(_, s)| !s.payload.is_empty())
                .cloned()
                .collect();
            assert!(
                !tail.is_empty(),
                "reopen sent no tail: {}",
                timeline(&lab.air)
            );
            assert!(
                tail.iter().all(|(t, _)| ms_of(*t).abs_diff(21_200) <= 1),
                "reopen did not send within 1 ms: {}",
                timeline(&lab.air)
            );
            let mut bytes = Vec::new();
            for (_, seg) in &tail {
                let off = seg.seq.wrapping_sub(srv) as usize;
                assert!(off >= acked as usize, "reopen resent offset {off}");
                bytes.extend_from_slice(&seg.payload);
            }
            assert_eq!(bytes, data[acked as usize..]);
            lab.deliver(
                21_220,
                cli,
                srv.wrapping_add(data.len() as u32).wrapping_add(1),
                TCP_ACK,
                8_000,
                &[],
            );
            lab.run_to(21_400);
            let later = sent_tcp(&lab.air)
                .into_iter()
                .filter(|(t, s)| ms_of(*t) > 21_220 && !s.payload.is_empty())
                .count();
            assert_eq!(
                later,
                0,
                "acked tail was sent again: {}",
                timeline(&lab.air)
            );
            assert!(lab.net.tcp_is_open(id));
        },
    );
}

#[test]
fn window_reopens_partway_without_a_second_copy() {
    prove(
        47098,
        48_000,
        0,
        Some(1436),
        &[200, 400],
        |lab, id, srv, cli| {
            let data: Vec<u8> = (0..2_000).map(|i| (i % 251) as u8).collect();
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, &data).unwrap();
            lab.run_to(150);
            assert!(
                payloads(&lab.air).is_empty(),
                "data left into a zero window: {}",
                timeline(&lab.air)
            );
            let mut expect = 0usize;
            let mut t = 200u64;
            lab.deliver(t, cli, srv, TCP_ACK, 500, &[]);
            while expect < data.len() {
                t += 10;
                lab.run_to(t);
                let got: Vec<u8> = payloads(&lab.air)
                    .into_iter()
                    .flat_map(|(_, p, _)| p)
                    .collect();
                assert!(
                    got.len() >= expect && got.len() <= data.len(),
                    "sent {} bytes of {}",
                    got.len(),
                    data.len()
                );
                assert_eq!(&got[..], &data[..got.len()]);
                if got.len() > expect {
                    expect = got.len();
                    lab.deliver(t, cli, srv.wrapping_add(expect as u32), TCP_ACK, 500, &[]);
                }
                assert!(
                    t < 10_000,
                    "partial window did not finish: {}",
                    timeline(&lab.air)
                );
            }
            lab.run_to(t + 500);
            let got: Vec<u8> = payloads(&lab.air)
                .into_iter()
                .flat_map(|(_, p, _)| p)
                .collect();
            assert_eq!(got, data, "partial reopen duplicated or dropped bytes");
        },
    );
}

#[test]
fn shrink_below_in_flight_does_not_resend_acknowledged_bytes() {
    prove(
        47099,
        49_000,
        8_000,
        Some(1436),
        &[130],
        |lab, id, srv, cli| {
            let data: Vec<u8> = (0..3_000).map(|i| (i % 251) as u8).collect();
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, &data).unwrap();
            lab.run_to(120);
            lab.deliver(130, cli, srv.wrapping_add(1_436), TCP_ACK, 300, &[]);
            lab.run_to(400);
            for (t, seg) in sent_tcp(&lab.air) {
                if seg.payload.is_empty() {
                    continue;
                }
                let off = seg.seq.wrapping_sub(srv) as usize;
                assert!(off + seg.payload.len() <= data.len());
                assert_eq!(&seg.payload[..], &data[off..off + seg.payload.len()]);
                assert!(
                    ms_of(t) <= 150 || off >= 1_436,
                    "resent accepted bytes at offset {off}"
                );
            }
        },
    );
}

#[test]
fn fin_wait_1_advances_through_a_one_byte_window() {
    prove(47100, 50_000, 1, Some(1436), &[100], |lab, id, srv, cli| {
        let data: Vec<u8> = (0..40).map(|i| i as u8).collect();
        lab.run_to(100);
        lab.net.tcp_write(t_ms(100), id, &data).unwrap();
        lab.net.tcp_close(t_ms(100), id).unwrap();
        let mut got = Vec::new();
        let mut t = 110u64;
        while got.len() < data.len() {
            lab.run_to(t);
            got = payloads(&lab.air)
                .into_iter()
                .flat_map(|(_, p, _)| p)
                .collect();
            assert_eq!(&got[..], &data[..got.len()]);
            if !got.is_empty() {
                lab.deliver(t, cli, srv.wrapping_add(got.len() as u32), TCP_ACK, 1, &[]);
            }
            t += 10;
            assert!(
                t < 5_000,
                "1-byte window stalled at {} bytes: {}",
                got.len(),
                timeline(&lab.air)
            );
        }
        lab.run_to(t);
        assert!(
            sent_tcp(&lab.air)
                .iter()
                .any(|(_, s)| s.flags & TCP_FIN != 0),
            "FIN did not follow the last byte: {}",
            timeline(&lab.air)
        );
        lab.deliver(
            t,
            cli,
            srv.wrapping_add(data.len() as u32).wrapping_add(1),
            TCP_ACK,
            1,
            &[],
        );
        lab.run_to(t + 20);
        assert!(lab.net.tcp_is_open(id));
        assert!(lab.net.tcp_peer(id).is_some());
    });
}

#[test]
fn close_wait_then_last_ack_survives_a_zero_window() {
    prove(
        47101,
        51_000,
        8_000,
        Some(1436),
        &[100, 800],
        |lab, id, srv, cli| {
            lab.deliver(60, cli, srv, TCP_ACK | TCP_FIN, 8_000, &[]);
            let cli = cli.wrapping_add(1);
            lab.run_to(70);
            assert!(lab.net.tcp_peer_closed(id));
            let data: Vec<u8> = (0..400).map(|i| (i % 251) as u8).collect();
            lab.run_to(80);
            lab.net.tcp_write(t_ms(80), id, &data).unwrap();
            lab.net.tcp_close(t_ms(80), id).unwrap();
            lab.run_to(90);
            lab.deliver(100, cli, srv.wrapping_add(100), TCP_ACK, 0, &[]);
            lab.run_to(200);
            lab.deliver(800, cli, srv.wrapping_add(100), TCP_ACK, 8_000, &[]);
            lab.run_to(820);
            let got: Vec<u8> = payloads(&lab.air)
                .into_iter()
                .flat_map(|(_, p, _)| p)
                .collect();
            assert!(
                got.windows(data.len()).any(|w| w == data.as_slice()) || got == data,
                "close-wait did not deliver the bytes once: {} bytes, {}",
                got.len(),
                timeline(&lab.air)
            );
            for (_, seg) in sent_tcp(&lab.air) {
                if seg.payload.is_empty() {
                    continue;
                }
                let off = seg.seq.wrapping_sub(srv) as usize;
                if off < data.len() {
                    let n = seg.payload.len().min(data.len() - off);
                    assert_eq!(&seg.payload[..n], &data[off..off + n]);
                }
            }
            assert!(
                sent_tcp(&lab.air)
                    .iter()
                    .any(|(_, s)| s.flags & TCP_FIN != 0),
                "LAST-ACK never sent FIN: {}",
                timeline(&lab.air)
            );
            lab.deliver(
                830,
                cli,
                srv.wrapping_add(data.len() as u32).wrapping_add(1),
                TCP_ACK,
                8_000,
                &[],
            );
            lab.run_to(850);
            assert!(
                lab.net.tcp_peer(id).is_none(),
                "LAST-ACK stayed up after the FIN was acked"
            );
        },
    );
}

#[test]
fn tcp_unlisten_closes_only_an_app_port() {
    let mut lab = Lab::new(0, None);
    let (id, _, _) = lab.handshake(47102, 52_000, 8_000, Some(1436), 30);
    lab.net.tcp_unlisten(7000);
    lab.run_to(100);
    lab.net.tcp_write(t_ms(100), id, b"still-open").unwrap();
    lab.run_to(120);
    let sent: Vec<Vec<u8>> = payloads(&lab.air).into_iter().map(|(_, p, _)| p).collect();
    assert_eq!(sent, vec![b"still-open".to_vec()]);
    assert!(lab.net.tcp_is_open(id));
    let before = sent_tcp(&lab.air).len();
    lab.deliver_bytes(
        140,
        sta_tcp(47103, 7000, 9_000, 0, TCP_SYN, 8_000, Some(1436), &[]),
    );
    lab.run_to(150);
    assert_eq!(
        sent_tcp(&lab.air)[before].1.flags,
        TCP_RST | TCP_ACK,
        "unlistened app port still accepted: {}",
        timeline(&lab.air)
    );
    assert!(
        lab.net.tcp_listen(7000),
        "port 7000 was not free after unlisten"
    );
    let before = sent_tcp(&lab.air).len();
    lab.deliver_bytes(
        160,
        sta_tcp(47104, 7000, 9_100, 0, TCP_SYN, 8_000, Some(1436), &[]),
    );
    lab.run_to(170);
    assert_eq!(
        sent_tcp(&lab.air)[before].1.flags & (TCP_SYN | TCP_ACK),
        TCP_SYN | TCP_ACK,
        "listen after unlisten did not answer: {}",
        timeline(&lab.air)
    );
}

#[test]
fn split_patterns_around_persist_match_including_clone_rewind() {
    let cuts = [599u64, 600, 601, 1_599, 1_600, 1_601];
    prove(47080, 34_000, 0, Some(1436), &cuts, |lab, id, srv, cli| {
        lab.run_to(100);
        lab.net.tcp_write(t_ms(100), id, b"edge").unwrap();
        ack_zero(lab, 650, cli, srv);
        lab.deliver(1_700, cli, srv, TCP_ACK, 8_000, &[]);
        lab.run_to(2_300);
        assert!(lab.net.tcp_is_open(id));
        assert!(payloads(&lab.air).iter().any(|(_, p, _)| p == b"edge"));
    });
}

#[test]
fn fin_wait_2_timeout_reclaims_silently_and_is_deterministic_across_splits_and_rewind() {
    // 1. 16 connections enter FIN-WAIT-2 (server FIN ACKed, no client FIN); 17th SYN gets RST
    //    before 60 s and SYN+ACK after the 60 s FIN-WAIT-2 timeout reclaims them silently.
    let mut net = open_net(&[7000]);
    let mut air = Air::new(Script::default());
    deliver_at(&mut net, &mut air, ms(10.0), common::auth(0, 1));
    deliver_at(
        &mut net,
        &mut air,
        ms(11.0),
        common::assoc(common::SSID, None),
    );
    run_step(&mut net, &mut air, ms(20.0));

    let mut t = 25.0;
    let mut ids = Vec::new();
    for i in 0..16u16 {
        let sport = 47200 + i;
        let cli_isn = 50_000 + u32::from(i) * 100;
        let before = sent_tcp(&air).len();
        deliver_at(
            &mut net,
            &mut air,
            ms(t),
            sta_tcp(sport, 7000, cli_isn, 0, TCP_SYN, 8_000, Some(1436), &[]),
        );
        run_step(&mut net, &mut air, ms(t + 4.0));
        let srv_seq = sent_tcp(&air)[before..]
            .last()
            .unwrap()
            .1
            .seq
            .wrapping_add(1);
        deliver_at(
            &mut net,
            &mut air,
            ms(t + 5.0),
            sta_tcp(sport, 7000, cli_isn + 1, srv_seq, TCP_ACK, 8_000, None, &[]),
        );
        let id = net.tcp_accept(7000).expect("accepted");
        net.tcp_close(ms(t + 6.0), id).unwrap();
        run_step(&mut net, &mut air, ms(t + 10.0));
        deliver_at(
            &mut net,
            &mut air,
            ms(t + 11.0),
            sta_tcp(
                sport,
                7000,
                cli_isn + 1,
                srv_seq.wrapping_add(1),
                TCP_ACK,
                8_000,
                None,
                &[],
            ),
        );
        assert!(net.tcp_is_open(id));
        ids.push(id);
        t += 15.0;
    }

    let before_exp = t + 50_000.0;
    let seen = sent_tcp(&air).len();
    deliver_at(
        &mut net,
        &mut air,
        ms(before_exp),
        sta_tcp(47300, 7000, 99_000, 0, TCP_SYN, 8_000, Some(1436), &[]),
    );
    run_step(&mut net, &mut air, ms(before_exp + 4.0));
    assert_eq!(sent_tcp(&air)[seen].1.flags, TCP_RST | TCP_ACK);

    let segs_before_expiry = sent_tcp(&air).len();
    let after_exp = t + 61_000.0;
    run_step(&mut net, &mut air, ms(after_exp));
    assert_eq!(
        sent_tcp(&air).len(),
        segs_before_expiry,
        "FIN-WAIT-2 expiry must drop slots silently without RST"
    );
    assert!(ids.iter().all(|&id| net.tcp_peer(id).is_none()));

    deliver_at(
        &mut net,
        &mut air,
        ms(after_exp + 5.0),
        sta_tcp(47301, 7000, 99_100, 0, TCP_SYN, 8_000, Some(1436), &[]),
    );
    run_step(&mut net, &mut air, ms(after_exp + 9.0));
    assert_eq!(
        sent_tcp(&air)[segs_before_expiry].1.flags,
        TCP_SYN | TCP_ACK
    );

    // 2. Split-run (random + picosecond boundary) and Clone/rewind determinism across the 60 s deadline.
    let setup = || {
        let mut net = open_net(&[7000]);
        let mut air = Air::new(Script::default());
        deliver_at(&mut net, &mut air, ms(10.0), common::auth(0, 1));
        deliver_at(
            &mut net,
            &mut air,
            ms(11.0),
            common::assoc(common::SSID, None),
        );
        run_step(&mut net, &mut air, ms(20.0));
        deliver_at(
            &mut net,
            &mut air,
            ms(30.0),
            sta_tcp(47400, 7000, 10_000, 0, TCP_SYN, 8_000, Some(1436), &[]),
        );
        run_step(&mut net, &mut air, ms(34.0));
        let srv_seq = sent_tcp(&air).last().unwrap().1.seq.wrapping_add(1);
        deliver_at(
            &mut net,
            &mut air,
            ms(35.0),
            sta_tcp(47400, 7000, 10_001, srv_seq, TCP_ACK, 8_000, None, &[]),
        );
        let id = net.tcp_accept(7000).unwrap();
        run_step(&mut net, &mut air, ms(100.0));
        net.tcp_close(ms(100.0), id).unwrap();
        run_step(&mut net, &mut air, ms(110.0));
        // Entering FIN-WAIT-2 at 150 ms arms the 60 s deadline at 60_150 ms.
        deliver_at(
            &mut net,
            &mut air,
            ms(150.0),
            sta_tcp(
                47400,
                7000,
                10_001,
                srv_seq.wrapping_add(1),
                TCP_ACK,
                8_000,
                None,
                &[],
            ),
        );
        (net, air, id, srv_seq)
    };

    let deadline_ps = 60_150u64 * 1_000_000_000;
    let late_ack_at = ms(60_200.0);
    let until = ms(60_250.0);

    let (mut want_net, mut want_air, id, srv_seq) = setup();
    let segs_at_fw2 = sent_tcp(&want_air).len();
    run_step(&mut want_net, &mut want_air, Time::from_ps(deadline_ps - 1));
    assert!(want_net.tcp_is_open(id));
    run_step(&mut want_net, &mut want_air, Time::from_ps(deadline_ps));
    assert!(want_net.tcp_peer(id).is_none());
    assert_eq!(sent_tcp(&want_air).len(), segs_at_fw2);
    deliver_at(
        &mut want_net,
        &mut want_air,
        late_ack_at,
        sta_tcp(
            47400,
            7000,
            10_001,
            srv_seq.wrapping_add(1),
            TCP_ACK,
            8_000,
            None,
            &[],
        ),
    );
    run_step(&mut want_net, &mut want_air, until);
    assert_eq!(sent_tcp(&want_air)[segs_at_fw2].1.flags, TCP_RST);

    // Exact picosecond splits and Clone/rewind right around the FIN-WAIT-2 deadline.
    for offs in [-2i64, -1, 0, 1, 2] {
        let cut = Time::from_ps((deadline_ps as i64 + offs) as u64);
        let (mut net, mut air, _, srv) = setup();
        run_step(&mut net, &mut air, cut);
        let ckpt_net = net.clone();
        let ckpt_air = air.clone();

        let finish = |n: &mut Network, a: &mut Air| {
            deliver_at(
                n,
                a,
                late_ack_at,
                sta_tcp(
                    47400,
                    7000,
                    10_001,
                    srv.wrapping_add(1),
                    TCP_ACK,
                    8_000,
                    None,
                    &[],
                ),
            );
            run_step(n, a, until);
        };
        finish(&mut net, &mut air);
        assert_same(
            &air.seen,
            &want_air.seen,
            &net,
            &want_net,
            &format!("fw2 split offset {offs} ps"),
        );

        let mut re_net = net.clone();
        let mut re_air = air.clone();
        re_net.clone_from(&ckpt_net);
        re_air.clone_from(&ckpt_air);
        finish(&mut re_net, &mut re_air);
        assert_same(
            &re_air.seen,
            &want_air.seen,
            &re_net,
            &want_net,
            &format!("fw2 rewind offset {offs} ps"),
        );
    }

    // Random split schedules across the full 60 s FIN-WAIT-2 window.
    for seed in 1..=8u64 {
        let (mut net, mut air, _, srv) = setup();
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let mut cur = ms(150.0);
        while cur < late_ack_at {
            let span = late_ack_at.as_ps() - cur.as_ps();
            let reach = 1u64 << rng.below(44);
            let next = Time::from_ps(cur.as_ps() + 1 + rng.below(reach.min(span)));
            run_step(&mut net, &mut air, next);
            cur = next;
        }
        deliver_at(
            &mut net,
            &mut air,
            late_ack_at,
            sta_tcp(
                47400,
                7000,
                10_001,
                srv.wrapping_add(1),
                TCP_ACK,
                8_000,
                None,
                &[],
            ),
        );
        run_step(&mut net, &mut air, until);
        assert_same(
            &air.seen,
            &want_air.seen,
            &net,
            &want_net,
            &format!("fw2 random split seed {seed}"),
        );
    }
}

/// Peer ACKs part of an in-flight burst and shrinks its window to 0, then answers every
/// retransmission. RFC 9293 MUST-34/35 and SHLD-17: that is a zero-window probe, and the
/// connection stays up. The gap between probes backs off to the 4 s cap.
#[test]
fn window_shrinks_to_zero_with_data_in_flight_keeps_probing() {
    prove(
        47090,
        40_000,
        8_000,
        Some(1436),
        &[130, 630, 16_000],
        |lab, id, srv, cli| {
            let stream = vec![7u8; 3_000];
            lab.run_to(100);
            assert_eq!(lab.net.tcp_write(t_ms(100), id, &stream).unwrap(), 3_000);
            lab.run_to(120);
            let ack = srv.wrapping_add(1_436);
            lab.deliver(130, cli, ack, TCP_ACK, 0, &[]);
            let mut seen = payloads(&lab.air).len();
            let mut cursor = 200u64;
            while cursor <= 22_000 {
                lab.run_to(cursor);
                let n = payloads(&lab.air).len();
                if n > seen {
                    lab.deliver(cursor, cli, ack, TCP_ACK, 0, &[]);
                    seen = n;
                }
                assert!(
                    lab.net.tcp_is_open(id) && lab.net.tcp_peer(id).is_some(),
                    "aborted at {cursor} ms while the peer answered every zero-window retransmission: {}",
                    timeline(&lab.air)
                );
                cursor += 100;
            }
            let times: Vec<u64> = payloads(&lab.air)
                .into_iter()
                .map(|(t, _, _)| ms_of(t))
                .filter(|t| *t > 200)
                .collect();
            assert!(
                times.len() > 6,
                "expected probes past the six-loss abort, got {times:?}: {}",
                timeline(&lab.air)
            );
            let gaps: Vec<u64> = times.windows(2).map(|w| w[1] - w[0]).collect();
            assert!(
                gaps.iter().any(|gap| (3_800..4_200).contains(gap)),
                "probe backoff never reached the 4 s cap: {gaps:?}"
            );
            for (_, seg) in sent_tcp(&lab.air) {
                if seg.payload.is_empty() || seg.flags & TCP_SYN != 0 {
                    continue;
                }
                let off = seg.seq.wrapping_sub(srv) as usize;
                assert!(
                    off + seg.payload.len() <= stream.len(),
                    "segment at {off} runs past the stream"
                );
                assert_eq!(&seg.payload[..], &stream[off..off + seg.payload.len()]);
            }
        },
    );
}

/// Data and FIN are already in flight. The peer ACKs the data, leaves the FIN, and advertises
/// window 0, answering every FIN retransmission. The FIN stays a probe; the connection stays up.
#[test]
fn peer_acks_data_not_fin_on_a_zero_window_keeps_probing() {
    prove(
        47091,
        41_000,
        8_000,
        Some(1436),
        &[130, 630, 16_000],
        |lab, id, srv, cli| {
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, b"hello").unwrap();
            lab.net.tcp_close(t_ms(100), id).unwrap();
            lab.run_to(120);
            let ack = srv.wrapping_add(5);
            lab.deliver(130, cli, ack, TCP_ACK, 0, &[]);
            let mut seen = payloads(&lab.air).len();
            let mut cursor = 200u64;
            while cursor <= 22_000 {
                lab.run_to(cursor);
                let n = payloads(&lab.air).len();
                if n > seen {
                    lab.deliver(cursor, cli, ack, TCP_ACK, 0, &[]);
                    seen = n;
                }
                assert!(
                    lab.net.tcp_peer(id).is_some(),
                    "aborted at {cursor} ms while the peer answered every FIN probe: {}",
                    timeline(&lab.air)
                );
                cursor += 100;
            }
            let fins: Vec<u64> = payloads(&lab.air)
                .into_iter()
                .filter(|(_, _, flags)| flags & TCP_FIN != 0)
                .map(|(t, _, _)| ms_of(t))
                .collect();
            assert!(
                fins.len() > 7,
                "FIN probes stopped at the loss limit: {fins:?} {}",
                timeline(&lab.air)
            );
            let gaps: Vec<u64> = fins.windows(2).map(|w| w[1] - w[0]).collect();
            assert!(
                gaps.iter().any(|gap| (3_800..4_200).contains(gap)),
                "FIN probe backoff never reached the 4 s cap: {gaps:?}"
            );
        },
    );
}

/// After three answered probes the window opens. The unacknowledged tail is sent once, in
/// order, and a prompt ACK produces no second copy.
#[test]
fn zero_window_data_in_flight_is_sent_once_when_the_window_opens() {
    prove(
        47092,
        42_000,
        8_000,
        Some(1436),
        &[130, 700, 3_700],
        |lab, id, srv, cli| {
            let stream = vec![9u8; 2_000];
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, &stream).unwrap();
            lab.run_to(120);
            let ack = srv.wrapping_add(1_436);
            lab.deliver(130, cli, ack, TCP_ACK, 0, &[]);
            let base = payloads(&lab.air).len();
            let mut extra = 0usize;
            let mut cursor = 200u64;
            while extra < 3 {
                cursor += 100;
                lab.run_to(cursor);
                let n = payloads(&lab.air).len() - base;
                if n > extra {
                    lab.deliver(cursor, cli, ack, TCP_ACK, 0, &[]);
                    extra = n;
                }
                assert!(
                    cursor < 20_000 && lab.net.tcp_is_open(id),
                    "did not see 3 answered probes: {}",
                    timeline(&lab.air)
                );
            }
            let open_at = cursor + 50;
            lab.deliver(open_at, cli, ack, TCP_ACK, 8_000, &[]);
            lab.run_to(open_at + 20);
            let fresh: Vec<_> = sent_tcp(&lab.air)
                .into_iter()
                .filter(|(t, seg)| ms_of(*t) + 5 >= open_at && !seg.payload.is_empty())
                .collect();
            let bytes: Vec<u8> = fresh
                .iter()
                .flat_map(|(_, seg)| seg.payload.clone())
                .collect();
            assert_eq!(
                bytes,
                stream[1_436..],
                "window open did not deliver the tail once: {}",
                timeline(&lab.air)
            );
            assert_eq!(
                fresh[0].1.seq, ack,
                "tail did not resume at the first unacked byte"
            );
            for pair in fresh.windows(2) {
                let prev = pair[0].1.seq.wrapping_add(pair[0].1.payload.len() as u32);
                assert_eq!(pair[1].1.seq, prev, "tail segments were not in order");
            }
            lab.deliver(
                open_at + 30,
                cli,
                srv.wrapping_add(stream.len() as u32),
                TCP_ACK,
                8_000,
                &[],
            );
            lab.run_to(open_at + 2_000);
            let later = sent_tcp(&lab.air)
                .into_iter()
                .filter(|(t, seg)| ms_of(*t) > open_at + 30 && !seg.payload.is_empty())
                .count();
            assert_eq!(
                later,
                0,
                "ACK of the tail was followed by another copy: {}",
                timeline(&lab.air)
            );
            assert!(lab.net.tcp_is_open(id));
        },
    );
}

/// A peer that shrinks the window to 0 and then goes silent is aborted on the same six-timeout
/// schedule as a silent peer: probes at 500 ms, 1 s, 2 s, 4 s, and abort one capped gap later.
#[test]
fn silent_peer_during_a_zero_window_aborts_on_the_retransmit_schedule() {
    prove(
        47093,
        43_000,
        8_000,
        Some(1436),
        &[130, 630, 19_600],
        |lab, id, srv, cli| {
            let stream = vec![7u8; 3_000];
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, &stream).unwrap();
            lab.run_to(120);
            lab.deliver(130, cli, srv.wrapping_add(1_436), TCP_ACK, 0, &[]);
            lab.run_to(19_600);
            assert!(
                lab.net.tcp_is_open(id),
                "aborted before a silent peer would: {}",
                timeline(&lab.air)
            );
            let got: Vec<Time> = payloads(&lab.air)
                .into_iter()
                .map(|(t, _, _)| t)
                .filter(|t| ms_of(*t) > 200)
                .collect();
            let want = persist_fires(130, 15_630);
            assert_eq!(
                got.len(),
                want.len(),
                "silent zero-window retransmits {}: {}",
                got.len(),
                timeline(&lab.air)
            );
            for (g, w) in got.iter().zip(&want) {
                assert_near(*g, *w, "silent zero-window retransmission");
            }
            lab.run_to(19_660);
            assert!(
                !lab.net.tcp_is_open(id) && lab.net.tcp_peer(id).is_none(),
                "a silent peer past the sixth timeout left the connection up: {}",
                timeline(&lab.air)
            );
        },
    );
    prove(
        47094,
        44_000,
        8_000,
        Some(1436),
        &[130, 19_600],
        |lab, id, srv, cli| {
            lab.run_to(100);
            lab.net.tcp_write(t_ms(100), id, b"hello").unwrap();
            lab.net.tcp_close(t_ms(100), id).unwrap();
            lab.run_to(120);
            lab.deliver(130, cli, srv.wrapping_add(5), TCP_ACK, 0, &[]);
            lab.run_to(19_600);
            assert!(
                lab.net.tcp_is_open(id),
                "FIN on a silent zero window aborted early: {}",
                timeline(&lab.air)
            );
            let got: Vec<Time> = payloads(&lab.air)
                .into_iter()
                .filter(|(_, _, flags)| flags & TCP_FIN != 0)
                .map(|(t, _, _)| t)
                .filter(|t| ms_of(*t) > 200)
                .collect();
            let want = persist_fires(130, 15_630);
            assert_eq!(
                got.len(),
                want.len(),
                "silent FIN probes: {}",
                timeline(&lab.air)
            );
            for (g, w) in got.iter().zip(&want) {
                assert_near(*g, *w, "silent FIN probe");
            }
            lab.run_to(19_660);
            assert!(
                !lab.net.tcp_is_open(id) && lab.net.tcp_peer(id).is_none(),
                "a silent FIN probe past the sixth timeout left the connection up"
            );
        },
    );
}

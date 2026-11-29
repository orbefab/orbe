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
        cfg = cfg.with_tcp_port(p);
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
        net.tcp_listen(7000);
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

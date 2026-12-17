//! The subnet behind the access point, through the air: a station joins, gets its keys, leases
//! an address, finds the router, looks up a time server and gets the time.

mod common;

use common::lan::{self, LEASE, ROUTER};
use common::{
    ANONCE, Air, BSSID, PASSPHRASE, STA, Script, Supplicant, at, by, clear, data_sent,
    keyed_network, ms, network, open_subnet_session, subnet_session,
};
use orbe_model::Time;
use orbe_model::air::{AirFrame, Ofdm, Preamble, Rate};
use orbe_net::{Config, Mac, Network, Security, Subnet};
use std::net::Ipv4Addr;

fn run(script: Script, until: Time, mut net: Network) -> Air {
    let mut air = Air::new(script);
    air.run_through(&mut net, until);
    air
}

/// The router's answers, in order, as (frame, MSDU).
fn answers(air: &Air, keyed: bool) -> Vec<(&AirFrame, Vec<u8>)> {
    let sta = Supplicant::new(PASSPHRASE);
    let mut pns = Vec::new();
    let out = (data_sent(air).into_iter())
        .map(|f| {
            assert_eq!(f.mpdu[4..10], STA.0);
            assert_eq!(f.mpdu[10..22], [BSSID.0, BSSID.0].concat());
            let msdu = if keyed {
                let (pn, msdu) = sta.open(&ANONCE, &f.mpdu).expect("a frame under the TK");
                pns.push(pn);
                msdu
            } else {
                assert_eq!(f.mpdu[1], 0x02);
                f.mpdu[24..].to_vec()
            };
            (f, msdu)
        })
        .collect();
    if keyed {
        assert_eq!(pns, (1..=pns.len() as u64).collect::<Vec<_>>());
    }
    out
}

/// Checks the answers to [`common::requests`]: one each but for the ARP probe, each at 54 Mb/s
/// and over within a millisecond of its request, and the time the station sets its clock to.
fn check_exchange(air: &Air, keyed: bool) {
    let answers = answers(air, keyed);
    let times = [
        at::DISCOVER,
        at::REQUEST,
        at::ARP,
        at::DNS,
        at::SNTP,
        at::PING,
        at::NXDOMAIN,
    ];
    assert_eq!(answers.len(), times.len(), "{answers:02x?}");
    for ((f, _), at) in answers.iter().zip(times) {
        assert!(
            ms(at) < f.start && f.end < ms(at + 1.0),
            "{:?} to {:?} for the request at {at} ms",
            f.start,
            f.end
        );
        // The station offers 54 Mb/s, the access point's fastest rate. Its Duration is SIFS
        // and a 34 us ACK at 24 Mb/s, the fastest mandatory rate at or below 54 (10.6.6.5).
        assert_eq!(f.rate, Rate::Ofdm(Ofdm::M54));
        assert_eq!(f.mpdu[2..4], 44u16.to_le_bytes());
    }
    let mut answers = answers.into_iter().map(|(_, msdu)| msdu);
    // Every other frame, management and EAPOL-Key alike, goes at 1 Mb/s, the lowest basic rate.
    let data = data_sent(air);
    for f in air.sent().into_iter().filter(|f| !data.contains(f)) {
        assert_eq!(
            (f.rate, &f.mpdu[2..4]),
            (Rate::Dsss1, &314u16.to_le_bytes()[..]),
            "{:02x?}",
            f.mpdu
        );
    }

    // DHCP (RFC 2131): the OFFER and the ACK of the first lease, to that address, with the
    // server, the lease time, the mask, the router and the DNS server.
    for kind in [lan::OFFER, lan::ACK] {
        let (sport, dst, dport, reply) = lan::read_udp(&answers.next().unwrap());
        assert_eq!((sport, dst, dport), (67, LEASE, 68));
        assert_eq!(reply[..8], [2, 1, 6, 0, 0xab, 0xcd, 0, 1]);
        assert_eq!(reply[16..20], LEASE);
        assert_eq!(reply[28..34], STA.0);
        let (got, options) = lan::dhcp_options(&reply);
        assert_eq!(got, kind);
        assert_eq!(
            options,
            vec![
                (54, ROUTER.to_vec()),
                (51, 86_400u32.to_be_bytes().to_vec()),
                (1, vec![255, 255, 255, 0]),
                (3, ROUTER.to_vec()),
                (6, ROUTER.to_vec()),
            ]
        );
    }

    // ARP (RFC 826): the router's address is at the BSSID.
    let reply = answers.next().unwrap();
    assert_eq!(reply[..8], [0xaa, 0xaa, 3, 0, 0, 0, 8, 6]);
    let mut want = vec![0, 1, 8, 0, 6, 4, 0, 2];
    want.extend(BSSID.0);
    want.extend(ROUTER);
    want.extend(STA.0);
    want.extend(LEASE);
    assert_eq!(reply[8..], want);

    // DNS (RFC 1035): pool.ntp.org is the router.
    let (sport, dst, dport, reply) = lan::read_udp(&answers.next().unwrap());
    assert_eq!((sport, dst, dport), (53, LEASE, 0xc001));
    assert_eq!(
        reply[..12],
        [0x4e, 0x21, 0x85, 0x80, 0, 1, 0, 1, 0, 0, 0, 0]
    );
    assert_eq!(reply[reply.len() - 4..], ROUTER);

    // SNTP (RFC 4330): a stratum 1 server whose Transmit Timestamp is the network's clock when
    // the request landed, 100 ms past 2026-01-01T00:00:00Z.
    let (sport, dst, dport, reply) = lan::read_udp(&answers.next().unwrap());
    assert_eq!((sport, dst, dport), (123, LEASE, 123));
    assert_eq!(reply.len(), 48);
    assert_eq!(reply[..2], [0x24, 1]);
    assert_eq!(reply[24..32], lan::NTP_SENT);
    let ntp = |at: usize| {
        let s = u64::from(u32::from_be_bytes(reply[at..at + 4].try_into().unwrap()));
        let f = u64::from(u32::from_be_bytes(
            reply[at + 4..at + 8].try_into().unwrap(),
        ));
        // Microseconds from 1970, as a station sets its clock.
        (s - 2_208_988_800) * 1_000_000 + ((f * 1_000_000) >> 32)
    };
    let sent = ntp(40);
    assert_eq!(sent, lan::EPOCH * 1_000_000 + 99_999);
    assert_eq!(ntp(40), ntp(32));
    assert_eq!(ntp(16), lan::EPOCH * 1_000_000);

    // ICMP (RFC 792): the echo comes back.
    let (protocol, dst, echo) = lan::read_ipv4(&answers.next().unwrap());
    assert_eq!((protocol, dst), (1, LEASE));
    assert_eq!(echo[..2], [0, 0]);
    assert_eq!(lan::checksum(&echo), 0);
    assert_eq!(echo[4..], *b"\x01\x01\x00\x07orbe ping");

    // An unknown name is NXDOMAIN.
    let (_, _, _, reply) = lan::read_udp(&answers.next().unwrap());
    assert_eq!(reply[..8], [0x4e, 0x22, 0x85, 0x83, 0, 1, 0, 0]);

    let rows: Vec<_> = (air.rows_seen().into_iter())
        .filter(|row| !row.contains("\"auth\"") && !row.contains("\"assoc\""))
        .filter(|row| !row.contains("\"handshake\""))
        .collect();
    let sta = "00:0d:93:82:36:3a";
    assert_eq!(
        rows,
        [
            format!(
                r#"{{"t_ps":60000000000,"event":"dhcp_ack","sta":"{sta}","ip":"192.168.1.100"}}"#
            ),
            format!(
                r#"{{"t_ps":90000000000,"event":"dns","sta":"{sta}","name":"pool.ntp.org","answer":"192.168.1.1"}}"#
            ),
            format!(
                r#"{{"t_ps":100000000000,"event":"sntp","sta":"{sta}","sent":"2026-01-01T00:00:00.100Z"}}"#
            ),
            format!(
                r#"{{"t_ps":115000000000,"event":"nxdomain","sta":"{sta}","name":"pool.ntp.orq"}}"#
            ),
        ]
    );
}

// Association, the 4-way handshake, DHCP, ARP, a DNS lookup of a time server and SNTP, every
// answer under CCMP-128 with rising PNs.
#[test]
fn a_station_joins_wpa2_and_gets_the_time() {
    let (script, until) = subnet_session();
    let air = run(script, until, keyed_network());
    assert!(air.rows_seen().iter().any(|row| row.contains("handshake")));
    check_exchange(&air, true);
}

#[test]
fn a_station_on_an_open_network_gets_the_same_answers_in_the_clear() {
    let (script, until) = open_subnet_session();
    let air = run(script, until, network(Security::Open));
    check_exchange(&air, false);
}

#[test]
fn the_clock_reads_the_configured_epoch_plus_the_simulated_time() {
    // 2026-03-14T09:26:00Z at time 0, and the request at 100 ms.
    let subnet = Subnet {
        epoch: 1_773_480_360,
        ..Subnet::default()
    };
    let config = Config::new(common::SSID, BSSID, common::channel(), Security::Open)
        .unwrap()
        .with_subnet(subnet)
        .unwrap();
    let (script, until) = open_subnet_session();
    let air = run(script, until, Network::new(config));
    assert!(
        (air.rows_seen().iter()).any(|row| row.ends_with(
            r#""event":"sntp","sta":"00:0d:93:82:36:3a","sent":"2026-03-14T09:26:00.100Z"}"#
        )),
        "{:?}",
        air.rows_seen()
    );
}

#[test]
fn a_subnet_whose_leases_leave_it_is_refused() {
    let config = Config::new(common::SSID, BSSID, common::channel(), Security::Open).unwrap();
    let subnet = Subnet {
        leases: 200,
        ..Subnet::default()
    };
    assert!(config.with_subnet(subnet).is_none());
}

/// An open station `sta` joins at `t` ms and sends a DISCOVER at `t + 2`.
fn join_and_discover(script: Script, sta: Mac, t: f64) -> Script {
    let discover = lan::dhcp(lan::DISCOVER, [0; 4], None, None);
    script
        .send(ms(t), by(sta, common::auth(0, 1)))
        .send(ms(t + 1.0), by(sta, common::assoc(common::SSID, None)))
        .send(ms(t + 2.0), clear(sta, Mac::BROADCAST, &discover))
}

// A station keeps its address when it leaves and joins again, and the next station gets the
// next one. A REQUEST for another station's address gets a NAK (RFC 2131 4.3.2).
#[test]
fn each_station_keeps_its_own_address() {
    let other = Mac([0x02, 0, 0, 0, 0, 2]);
    let script = join_and_discover(Script::default(), STA, 10.0).send(ms(20.0), common::deauth(3));
    let script = join_and_discover(script, STA, 30.0);
    let script = join_and_discover(script, other, 40.0);
    let request = lan::dhcp(lan::REQUEST, [0; 4], Some(LEASE), Some(ROUTER));
    let script = script.send(ms(50.0), clear(other, Mac::BROADCAST, &request));
    let air = run(script, ms(60.0), network(Security::Open));

    let offers: Vec<_> = (air.sent().into_iter())
        .filter(|f| f.mpdu[0] == 0x08)
        .map(|f| {
            let (_, dst, _, reply) = lan::read_udp(&f.mpdu[24..]);
            let (kind, _) = lan::dhcp_options(&reply);
            (Mac(f.mpdu[4..10].try_into().unwrap()), kind, dst)
        })
        .collect();
    assert_eq!(
        offers,
        [
            (STA, lan::OFFER, LEASE),
            (STA, lan::OFFER, LEASE),
            (other, lan::OFFER, lan::SECOND_LEASE),
            (other, lan::NAK, [255; 4]),
        ]
    );
    assert!((air.rows_seen().iter()).any(|row| {
        row.ends_with(r#""event":"dhcp_nak","sta":"02:00:00:00:00:02","ip":"192.168.1.100"}"#)
    }));
}

// A station that is not associated gets no answer, and neither does a frame in the clear on a
// WPA2 network.
#[test]
fn only_an_associated_station_past_the_controlled_port_is_answered() {
    let discover = lan::dhcp(lan::DISCOVER, [0; 4], None, None);
    let script = Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(ms(20.0), clear(STA, Mac::BROADCAST, &discover));
    let air = run(script, ms(30.0), network(Security::Open));
    assert!(data_sent(&air).is_empty());

    let (mut script, _) = subnet_session();
    script.steps.truncate(4);
    let script = script.send(ms(50.0), clear(STA, Mac::BROADCAST, &discover));
    let air = run(script, ms(60.0), keyed_network());
    assert!(data_sent(&air).is_empty());
}

// A station that offers only 1 and 2 Mb/s, as an 802.11 DSSS station does, gets its Data
// frames at 2 Mb/s with the long preamble, the access point's Capability Information having no
// Short Preamble. Their Duration is SIFS and a 248 us ACK at 2 Mb/s. Management frames stay at
// 1 Mb/s.
#[test]
fn a_station_that_offers_only_1_and_2_mbps_gets_2_mbps() {
    let discover = lan::dhcp(lan::DISCOVER, [0; 4], None, None);
    let script = Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(
            ms(11.0),
            common::assoc_rates(common::SSID, None, &[0x82, 0x84], &[]),
        )
        .send(ms(12.0), clear(STA, Mac::BROADCAST, &discover));
    let air = run(script, ms(20.0), network(Security::Open));
    let sent = air.sent();
    assert_eq!(sent.len(), 3);
    for f in &sent[..2] {
        assert_eq!(f.rate, Rate::Dsss1);
    }
    let offer = sent[2];
    let two = Rate::Dsss2(Preamble::Long);
    assert_eq!(offer.rate, two);
    assert_eq!(
        offer.end.as_ps() - offer.start.as_ps(),
        two.airtime(offer.mpdu.len() + 4)
    );
    assert_eq!(offer.mpdu[2..4], 258u16.to_le_bytes());
    let (_, _, _, reply) = lan::read_udp(&offer.mpdu[24..]);
    assert_eq!(lan::dhcp_options(&reply).0, lan::OFFER);
}

// The answers go at a rate the access point advertises: its Association Response names 54
// Mb/s, and 1 Mb/s, where management frames go, as basic.
#[test]
fn the_access_point_advertises_the_rates_it_sends_at() {
    let (script, until) = open_subnet_session();
    let air = run(script, until, network(Security::Open));
    let response = air.sent()[1];
    assert_eq!(response.mpdu[0], 0x10);
    // After Capability Information, Status Code and AID: Supported Rates, then Extended.
    let mut body = &response.mpdu[24 + 6..];
    let mut rates = Vec::new();
    while let [id, len, rest @ ..] = body {
        let (contents, after) = rest.split_at(usize::from(*len));
        if *id == 1 || *id == 50 {
            rates.extend(contents);
        }
        body = after;
    }
    assert!(rates.contains(&0x82));
    assert!(rates.contains(&0x6c));
}

// The network's clock must stay within what its rows write, a four-digit year (RFC 3339 5.6),
// for the longest run: so an epoch near the end of u64 is refused, which would overflow.
#[test]
fn an_epoch_past_year_9999_is_refused() {
    let config = Config::new(common::SSID, BSSID, common::channel(), Security::Open).unwrap();
    for epoch in [u64::MAX, 253_402_300_800] {
        let subnet = Subnet {
            epoch,
            ..Subnet::default()
        };
        assert!(config.clone().with_subnet(subnet).is_none(), "{epoch}");
    }
}

// 11.2.3.2: a station that wakes by sending a Data frame gets the frames held for it
// before the answer to that frame, in the order the router made them.
#[test]
fn a_station_that_wakes_gets_its_held_frames_first() {
    let dozing = |mut f: Vec<u8>| {
        f[1] |= 0x10;
        f
    };
    let script = Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(ms(11.0), common::assoc(common::SSID, None))
        .send(ms(20.0), common::null(true))
        .send(
            ms(30.0),
            dozing(clear(STA, BSSID, &lan::ping(1, 1, b"one"))),
        )
        .doze(ms(30.5), ms(39.5))
        .send(ms(40.0), clear(STA, BSSID, &lan::ping(1, 2, b"two")));
    let air = run(script, ms(50.0), network(Security::Open));
    let echoes: Vec<_> = (data_sent(&air).into_iter())
        .map(|f| {
            let (protocol, _, echo) = lan::read_ipv4(&f.mpdu[24..]);
            assert_eq!(protocol, 1);
            assert!(f.start > ms(40.0));
            echo[4..].to_vec()
        })
        .collect();
    assert_eq!(
        echoes,
        [
            b"\x00\x01\x00\x01one".to_vec(),
            b"\x00\x01\x00\x02two".to_vec()
        ]
    );
}

// Linux mac80211, the reference access point, sends a frame of the control port protocol, as
// EAPOL is, at the lowest basic rate (net/mac80211/tx.c sets IEEE80211_TX_CTL_USE_MINRATE),
// and the rest of its unicast data at the fastest rate both ends name.
#[test]
fn eapol_key_frames_go_at_the_lowest_basic_rate() {
    let (script, until) = subnet_session();
    let air = run(script, until, keyed_network());
    let eapol: Vec<_> = (air.sent().into_iter())
        .filter(|f| f.mpdu.get(24..32) == Some(&common::hex("aaaa03000000888e")))
        .collect();
    assert_eq!(eapol.len(), 2, "messages 1 and 3");
    for f in eapol {
        assert_eq!(
            (f.rate, &f.mpdu[2..4]),
            (Rate::Dsss1, &314u16.to_le_bytes()[..])
        );
    }
    assert!(
        data_sent(&air)
            .iter()
            .all(|f| f.rate == Rate::Ofdm(Ofdm::M54))
    );
}

/// `f` with the Power Management bit set.
fn dozing(mut f: Vec<u8>) -> Vec<u8> {
    f[1] |= 0x10;
    f
}

/// The echo data of each ping reply the network sent, in air order.
fn echoes(air: &Air) -> Vec<Vec<u8>> {
    (data_sent(air).into_iter())
        .map(|f| {
            let (protocol, _, echo) = lan::read_ipv4(&f.mpdu[24..]);
            assert_eq!(protocol, 1);
            echo[4..].to_vec()
        })
        .collect()
}

// Frames to one station go out in the order the router made them, even when one is held for
// the dozing station and a later one is still in the access point's queue when it wakes.
#[test]
fn a_station_that_wakes_gets_its_frames_in_order() {
    let script = Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(ms(11.0), common::assoc(common::SSID, None))
        .send(ms(20.0), common::null(true))
        .send(
            ms(30.0),
            dozing(clear(STA, BSSID, &lan::ping(1, 0, b"zero"))),
        )
        .send(
            ms(40.0),
            dozing(clear(STA, BSSID, &lan::ping(1, 1, b"one"))),
        )
        .doze(ms(30.0), ms(40.1))
        .send(ms(40.2), clear(STA, BSSID, &lan::ping(1, 2, b"two")));
    let air = run(script, ms(50.0), network(Security::Open));
    assert_eq!(
        echoes(&air),
        [
            b"\x00\x01\x00\x00zero".to_vec(),
            b"\x00\x01\x00\x01one".to_vec(),
            b"\x00\x01\x00\x02two".to_vec(),
        ]
    );
}

/// The Association Request of [`common::assoc`] as a Reassociation Request from the same
/// access point (9.3.3.7).
fn reassoc() -> Vec<u8> {
    let mut f = common::assoc(common::SSID, None);
    f[0] = 0x20;
    let elements = f.split_off(24 + 4);
    f.extend(BSSID.0);
    f.extend(elements);
    f
}

// A frame held for a dozing station belongs to its association: a new (Re)Association drops
// it and records a `dropped` row, so the TIM no longer names the station and a PS-Poll gets a
// Null frame.
#[test]
fn a_new_association_drops_the_frames_held_for_the_old_one() {
    for request in [common::assoc(common::SSID, None), reassoc()] {
        let script = Script::default()
            .send(ms(10.0), common::auth(0, 1))
            .send(ms(11.0), common::assoc(common::SSID, None))
            .send(ms(20.0), common::null(true))
            .send(
                ms(30.0),
                dozing(clear(STA, BSSID, &lan::ping(1, 0, b"old"))),
            )
            .doze(ms(30.0), ms(39.5))
            .send(ms(40.0), request)
            .send(ms(105.0), common::ps_poll(1));
        let air = run(script, ms(110.0), network(Security::Open));
        assert!(
            air.rows_seen()
                .iter()
                .filter(|r| r.contains(r#""assoc""#))
                .count()
                == 2,
            "{:?}",
            air.rows_seen()
        );
        let dropped = format!(
            r#"{{"t_ps":{},"event":"dropped","sta":"{STA}"}}"#,
            ms(40.0).as_ps()
        );
        assert_eq!(
            air.rows_seen().iter().filter(|r| **r == dropped).count(),
            1,
            "{:?}",
            air.rows_seen()
        );
        assert!(echoes(&air).is_empty());
        let beacon = (air.aired().into_iter())
            .find(|f| f.mpdu[0] == 0x80 && f.start > ms(40.0))
            .unwrap();
        let tim = (common::elements(&beacon.mpdu).into_iter())
            .find(|(id, _)| *id == 5)
            .unwrap()
            .1;
        assert_eq!(tim, [0, 1, 0, 0]);
        let last = *air.sent().last().unwrap();
        assert_eq!(last.mpdu[..2], [0x48, 0x02]);
    }
}

// A station that leaves takes nothing more: an answer still queued for it when it sends a
// Deauthentication or Disassociation is dropped and recorded as `dropped`, as mac80211 flushes
// a removed station's queues.
#[test]
fn nothing_is_sent_to_a_station_that_left() {
    for leave in [
        common::deauth(3),
        common::hex(common::capture::DISASSOC_1050),
    ] {
        let script = Script::default()
            .send(ms(10.0), common::auth(0, 1))
            .send(ms(11.0), common::assoc(common::SSID, None))
            .send(ms(30.0), clear(STA, BSSID, &lan::ping(1, 0, b"gone")))
            .send(ms(30.1), leave);
        let air = run(script, ms(40.0), network(Security::Open));
        assert!(echoes(&air).is_empty(), "{:?}", air.rows_seen());
        let dropped = format!(
            r#"{{"t_ps":{},"event":"dropped","sta":"{STA}"}}"#,
            ms(30.1).as_ps()
        );
        assert_eq!(
            air.rows_seen().iter().filter(|r| **r == dropped).count(),
            1,
            "{:?}",
            air.rows_seen()
        );
    }
}

// Rule: `flush(at, sta)` discards only frames belonging to `sta`'s earlier association (held
// frames and queued bufferable frames with `ready <= at`), recording one `dropped` row per
// discarded frame. Frames queued for a time strictly after `at` (`ready > at`) have not arrived
// yet at `at` and stay in the queue; if `sta` is not associated when a queued MSDU's ready time
// arrives, it is dropped and recorded then.
#[test]
fn flush_drops_past_frames_loudly_and_keeps_future_ones() {
    let mut net = network(Security::Open);
    // Queue three MSDUs before the run starts:
    // 1. at 5 ms (before association at 11 ms): dropped when its ready time arrives.
    // 2. at 11 ms (exactly at association): ready <= assoc time, dropped by flush at 11 ms.
    // 3. at 30 ms (after association at 11 ms and re-association at 20 ms): kept and delivered.
    let early = lan::ping(2, 1, b"too-early");
    let at_assoc = lan::ping(2, 2, b"at-assoc");
    let after_assoc = lan::ping(2, 3, b"after-assoc");
    net.send_msdu(ms(5.0), STA, &early).unwrap();
    net.send_msdu(ms(11.0), STA, &at_assoc).unwrap();
    net.send_msdu(ms(30.0), STA, &after_assoc).unwrap();
    let script = Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(ms(11.0), common::assoc(common::SSID, None))
        .send(ms(20.0), reassoc());
    let air = run(script, ms(40.0), net);

    let sent_msdus: Vec<&[u8]> = data_sent(&air).into_iter().map(|f| &f.mpdu[24..]).collect();
    assert_eq!(sent_msdus, [after_assoc.as_slice()]);
    let dropped: Vec<&str> = air
        .rows_seen()
        .into_iter()
        .filter(|r| r.contains(r#""event":"dropped""#))
        .collect();
    assert_eq!(
        dropped,
        [
            format!(
                r#"{{"t_ps":{},"event":"dropped","sta":"{STA}"}}"#,
                ms(5.0).as_ps()
            ),
            format!(
                r#"{{"t_ps":{},"event":"dropped","sta":"{STA}"}}"#,
                ms(11.0).as_ps()
            ),
        ]
    );
}

// A waking station receives its older held frames before later-queued frames. When the transmit
// queue is not full, every frame airs in order with no drops; when the 16-slot queue is full,
// the older held frames win and the newest frames are dropped with one `dropped` row each.
#[test]
fn waking_station_delivers_held_frames_before_later_queued_frames() {
    let msdu = |id: u8| vec![0xaa, 0xaa, 0x03, 0, 0, 0, 0x08, 0x00, id];
    let ids = |air: &Air| -> Vec<u8> {
        data_sent(air)
            .into_iter()
            .map(|f| {
                assert_eq!(&f.mpdu[24..32], &[0xaa, 0xaa, 0x03, 0, 0, 0, 0x08, 0x00]);
                f.mpdu[32]
            })
            .collect()
    };
    fn drops(air: &Air) -> Vec<&str> {
        air.rows_seen()
            .into_iter()
            .filter(|r| r.contains(r#""event":"dropped""#))
            .collect()
    }

    let mut net = network(Security::Open);
    for id in 1..=8u8 {
        net.send_msdu(ms(21.0 + f64::from(id)), STA, &msdu(id))
            .unwrap();
    }
    let script = Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(ms(11.0), common::assoc(common::SSID, None))
        .send(ms(20.0), common::null(true))
        .send(ms(40.0), common::null(false));
    let mut air = Air::new(script);
    air.run_through(&mut net, ms(35.0));
    assert!(data_sent(&air).is_empty());
    assert!(drops(&air).is_empty());

    // Queue not full: ids 1..=9 air in order with no drops.
    let mut not_full_net = net.clone();
    let mut not_full_air = air.clone();
    not_full_net.send_msdu(ms(50.0), STA, &msdu(9)).unwrap();
    not_full_air.run_through(&mut not_full_net, ms(80.0));
    assert_eq!(ids(&not_full_air), (1..=9).collect::<Vec<u8>>());
    assert!(drops(&not_full_air).is_empty());

    // Queue full with 16 later frames (ids 9..=24): the 8 held frames (1..=8) and oldest 8
    // queued frames (9..=16) air in order, and the newest 8 frames (17..=24) are dropped.
    for id in 9..=24u8 {
        net.send_msdu(ms(50.0 + f64::from(id - 9)), STA, &msdu(id))
            .unwrap();
    }
    air.run_through(&mut net, ms(90.0));
    assert_eq!(ids(&air), (1..=16).collect::<Vec<u8>>());
    let expected = format!(
        r#"{{"t_ps":{},"event":"dropped","sta":"{STA}"}}"#,
        ms(40.0).as_ps()
    );
    assert_eq!(drops(&air), vec![expected.as_str(); 8]);
}

// A station with a static address, which never asks for a lease, has joined once it sends from
// it. A datagram or an ARP request for an address no host answers gets an `unreachable` row,
// since the router forwards nothing. A probe, a multicast and the router's own address do not.
// The router once dropped each with no row, and a static station never read as joined.
#[test]
fn a_static_station_joins_and_a_packet_past_the_router_is_unreachable() {
    let mine = [192, 168, 1, 50];
    let script = Script::default()
        .send(ms(10.0), common::auth(0, 1))
        .send(ms(20.0), common::assoc(common::SSID, None))
        .send(
            ms(25.0),
            clear(STA, Mac::BROADCAST, &lan::arp_request([0; 4], mine)),
        )
        .send(
            ms(30.0),
            clear(STA, Mac::BROADCAST, &lan::arp_request(mine, ROUTER)),
        )
        .send(
            ms(40.0),
            clear(STA, BSSID, &lan::udp(mine, 4000, [8, 8, 8, 8], 53, b"q")),
        )
        .send(
            ms(45.0),
            clear(
                STA,
                BSSID,
                &lan::udp(mine, 5353, [224, 0, 0, 251], 5353, b"m"),
            ),
        )
        .send(
            ms(50.0),
            clear(
                STA,
                Mac::BROADCAST,
                &lan::arp_request(mine, [192, 168, 1, 60]),
            ),
        );
    let mut net = network(Security::Open);
    let mut air = Air::new(script);
    air.run_through(&mut net, ms(60.0));
    assert_eq!(net.joined().ip(STA), Some(Ipv4Addr::from(mine)));
    let rows: Vec<_> = (air.rows_seen().into_iter())
        .filter(|row| row.contains("static_ip") || row.contains("unreachable"))
        .map(|row| {
            row.split_once(r#""event":"#)
                .expect("an event")
                .1
                .to_string()
        })
        .collect();
    assert_eq!(
        rows,
        [
            r#""static_ip","sta":"00:0d:93:82:36:3a","ip":"192.168.1.50"}"#,
            r#""unreachable","sta":"00:0d:93:82:36:3a","ip":"8.8.8.8"}"#,
            r#""unreachable","sta":"00:0d:93:82:36:3a","ip":"192.168.1.60"}"#,
        ]
    );
}

// A station that took a lease, left, and joined again with a static address holds the static
// one. The router keeps the lease for its MAC, which once kept it from reading as joined at all.
#[test]
fn a_station_back_with_a_static_address_after_a_lease_joins_with_it() {
    let mine = [192, 168, 1, 50];
    let request = lan::dhcp(lan::REQUEST, [0; 4], Some(LEASE), Some(ROUTER));
    let script = join_and_discover(Script::default(), STA, 10.0)
        .send(ms(15.0), clear(STA, Mac::BROADCAST, &request))
        .send(ms(20.0), common::deauth(3))
        .send(ms(30.0), common::auth(0, 1))
        .send(ms(31.0), common::assoc(common::SSID, None))
        .send(
            ms(35.0),
            clear(STA, Mac::BROADCAST, &lan::arp_request(mine, ROUTER)),
        );
    let mut net = network(Security::Open);
    let mut air = Air::new(script);
    air.run_through(&mut net, ms(18.0));
    assert_eq!(net.joined().ip(STA), Some(Ipv4Addr::from(LEASE)));
    air.run_through(&mut net, ms(40.0));
    assert_eq!(net.joined().ip(STA), Some(Ipv4Addr::from(mine)));
    assert!(
        (air.rows_seen().into_iter())
            .any(|row| row.contains(r#""static_ip""#) && row.contains(r#""ip":"192.168.1.50""#)),
        "{:?}",
        air.rows_seen()
    );
}

// A station that took a lease, left, and joined again renews it from the address it holds,
// unicast to the router (RFC 2131 §4.3.2). It is asking for a lease, not holding an address of
// its own, so it joins with the lease and no `static_ip` row. The renewal once read as a
// static address first, a row just before the router's ACK.
#[test]
fn a_station_back_renewing_its_lease_is_not_static() {
    let request = lan::dhcp(lan::REQUEST, [0; 4], Some(LEASE), Some(ROUTER));
    let renew = lan::dhcp(lan::REQUEST, LEASE, None, None);
    let script = join_and_discover(Script::default(), STA, 10.0)
        .send(ms(15.0), clear(STA, Mac::BROADCAST, &request))
        .send(ms(20.0), common::deauth(3))
        .send(ms(30.0), common::auth(0, 1))
        .send(ms(31.0), common::assoc(common::SSID, None))
        .send(ms(35.0), clear(STA, BSSID, &renew));
    let mut net = network(Security::Open);
    let mut air = Air::new(script);
    air.run_through(&mut net, ms(40.0));
    assert_eq!(net.joined().ip(STA), Some(Ipv4Addr::from(LEASE)));
    let rows = air.rows_seen();
    assert!(
        !rows.iter().any(|row| row.contains(r#""static_ip""#)),
        "{rows:?}"
    );
    let acks = (rows.iter())
        .filter(|row| row.contains(r#""dhcp_ack""#))
        .count();
    assert_eq!(acks, 2, "{rows:?}");
}

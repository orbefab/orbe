//! MQTT 3.1.1 topic name validation, topic filter validation, and wildcard matching (OASIS MQTT
//! 3.1.1 Section 4.7).

/// Validates an MQTT 3.1.1 Topic Name (used in PUBLISH and Will Topic).
///
/// Per Section 4.7.1.1 and 4.7.3:
/// - Must be at least 1 character long (`[MQTT-4.7.3-1]`).
/// - Must not contain the null character `U+0000` (`[MQTT-1.5.3-2]`).
/// - Must not contain wildcard characters `+` or `#` (`[MQTT-4.7.1-1]`, `[MQTT-3.3.2-2]`).
/// - Must fit in an MQTT UTF-8 encoded string (at most 65535 bytes, Section 1.5.3).
pub(crate) fn is_valid_topic_name(topic: &str) -> bool {
    !topic.is_empty() && topic.len() <= usize::from(u16::MAX) && !topic.contains(['\0', '+', '#'])
}

/// Validates an MQTT 3.1.1 Topic Filter (used in SUBSCRIBE and UNSUBSCRIBE).
///
/// Per Section 4.7.1 and 4.7.3:
/// - Must be at least 1 character long (`[MQTT-4.7.3-1]`).
/// - Must not contain the null character `U+0000` (`[MQTT-1.5.3-2]`).
/// - Must fit in an MQTT UTF-8 encoded string (at most 65535 bytes).
/// - `#` must occupy an entire level and must be the last level (`[MQTT-4.7.1-2]`).
/// - `+` must occupy an entire level (`[MQTT-4.7.1-3]`).
pub(crate) fn is_valid_topic_filter(filter: &str) -> bool {
    if filter.is_empty() || filter.len() > usize::from(u16::MAX) || filter.contains('\0') {
        return false;
    }
    let mut levels = filter.split('/').peekable();
    while let Some(level) = levels.next() {
        let is_last = levels.peek().is_none();
        if level.contains('#') && (level != "#" || !is_last) {
            return false;
        }
        if level.contains('+') && level != "+" {
            return false;
        }
    }
    true
}

/// Matches a validated MQTT 3.1.1 Topic Filter against a validated Topic Name (Section 4.7).
///
/// Enforces the `$` prefix rule (`[MQTT-4.7.2-1]`): filters beginning with `#` or `+` do not
/// match topics beginning with `$`.
pub(crate) fn topic_matches(filter: &str, topic: &str) -> bool {
    if !is_valid_topic_filter(filter) || !is_valid_topic_name(topic) {
        return false;
    }
    if topic.starts_with('$') && (filter.starts_with('#') || filter.starts_with('+')) {
        return false;
    }
    let mut f_levels = filter.split('/');
    let mut t_levels = topic.split('/');
    loop {
        match (f_levels.next(), t_levels.next()) {
            (Some("#"), _) => return true,
            (Some("+"), Some(_)) => continue,
            (Some(fl), Some(tl)) if fl == tl => continue,
            (None, None) => return true,
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topic_name_validation_rejects_empty_wildcards_and_null() {
        for valid in [
            "a",
            "/",
            "/finance",
            "sport/tennis/player1",
            "sport/tennis/player1/",
            "a//b",
            "$SYS/broker/clients",
            "Accounts payable",
        ] {
            assert!(is_valid_topic_name(valid), "should be valid: {valid:?}");
        }
        for invalid in ["", "#", "+", "a/#", "a/+/b", "a+b", "a#b", "a\0b", "\0"] {
            assert!(
                !is_valid_topic_name(invalid),
                "should be invalid: {invalid:?}"
            );
        }
        let too_long = "a".repeat(usize::from(u16::MAX) + 1);
        assert!(!is_valid_topic_name(&too_long));
    }

    #[test]
    fn topic_filter_validation_follows_mqtt_3_1_1_section_4_7() {
        // Spec 4.7.1.2 & 4.7.1.3 valid examples.
        for valid in [
            "#",
            "/#",
            "sport/tennis/player1/#",
            "sport/tennis/#",
            "+",
            "+/tennis/#",
            "sport/+/player1",
            "+/+",
            "/+",
            "+/",
            "/",
            "$SYS/#",
            "$SYS/monitor/+",
            "a//+/b/#",
        ] {
            assert!(is_valid_topic_filter(valid), "should be valid: {valid:?}");
        }
        // Spec 4.7.1.2 & 4.7.1.3 invalid examples.
        for invalid in [
            "",
            "sport/tennis#",
            "sport/tennis/#/ranking",
            "#/",
            "##",
            "sport+",
            "sport/+a",
            "sport/a+",
            "++",
            "a/\0/b",
        ] {
            assert!(
                !is_valid_topic_filter(invalid),
                "should be invalid: {invalid:?}"
            );
        }
    }

    // Complete table of examples from OASIS MQTT 3.1.1 Sections 4.7.1.2, 4.7.1.3, 4.7.2, 4.7.3.
    #[test]
    fn wildcard_matching_covers_spec_examples() {
        let cases: &[(&str, &str, bool)] = &[
            // Exact matching and case sensitivity (4.7.3).
            ("Accounts", "Accounts", true),
            ("Accounts", "accounts", false),
            ("Accounts payable", "Accounts payable", true),
            ("/finance", "finance", false),
            ("/finance", "/finance", true),
            ("/", "/", true),
            // Multi-level '#' wildcard (4.7.1.2), including parent level.
            ("sport/tennis/player1/#", "sport/tennis/player1", true),
            (
                "sport/tennis/player1/#",
                "sport/tennis/player1/ranking",
                true,
            ),
            (
                "sport/tennis/player1/#",
                "sport/tennis/player1/score/wimbledon",
                true,
            ),
            ("sport/tennis/player1/#", "sport/tennis", false),
            ("sport/tennis/player1/#", "sport/tennis/player2", false),
            ("#", "sport/tennis/player1", true),
            ("#", "/", true),
            ("#", "/finance", true),
            ("/#", "/", true),
            ("/#", "/finance", true),
            ("/#", "finance", false),
            ("a/#", "a", true),
            ("a/#", "a/", true),
            ("a/#", "a/b/c", true),
            ("a/#", "ab", false),
            // Single-level '+' wildcard (4.7.1.3).
            ("sport/tennis/+", "sport/tennis/player1", true),
            ("sport/tennis/+", "sport/tennis/player2", true),
            ("sport/tennis/+", "sport/tennis/player1/ranking", false),
            ("sport/tennis/+", "sport/tennis", false),
            ("sport/tennis/+", "sport/tennis/", true),
            ("+", "/finance", false),
            ("+/+", "/finance", true),
            ("/+", "/finance", true),
            ("+", "finance", true),
            ("+/tennis/#", "sport/tennis", true),
            ("+/tennis/#", "sport/tennis/player1/ranking", true),
            ("+/tennis/#", "sport/football/player1", false),
            ("sport/+/player1", "sport/tennis/player1", true),
            ("sport/+/player1", "sport//player1", true),
            ("sport/+/player1", "sport/player1", false),
            // '$' server topics (4.7.2).
            ("#", "$SYS/monitor/Clients", false),
            ("#", "$SYS", false),
            ("+/monitor/Clients", "$SYS/monitor/Clients", false),
            ("+", "$SYS", false),
            ("+/+", "$SYS/a", false),
            ("$SYS/#", "$SYS", true),
            ("$SYS/#", "$SYS/monitor/Clients", true),
            ("$SYS/monitor/+", "$SYS/monitor/Clients", true),
            ("$SYS/monitor/Clients", "$SYS/monitor/Clients", true),
            // Non-leading '$' is matched normally by wildcards.
            ("a/+/c", "a/$b/c", true),
            ("#", "a/$b", true),
        ];
        for &(filter, topic, want) in cases {
            assert_eq!(
                topic_matches(filter, topic),
                want,
                "filter={filter:?} topic={topic:?}"
            );
        }
    }
}

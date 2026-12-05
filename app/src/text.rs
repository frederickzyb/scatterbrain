//! Relative time wording for the "Last" line and the weekly list.

pub fn relative(ms_ago: i64) -> String {
    let m = ms_ago.max(0) / 60_000;
    let h = m / 60;
    let d = h / 24;
    if m < 1 {
        "just now".into()
    } else if m < 60 {
        format!("{m} min ago")
    } else if h < 24 {
        format!("{h} h ago")
    } else if d == 1 {
        "yesterday".into()
    } else if d < 14 {
        format!("{d} days ago")
    } else if d < 60 {
        format!("{} weeks ago", d / 7)
    } else {
        format!("{} months ago", d / 30)
    }
}

/// `max` is how many characters of item text fit before the time; the caller
/// passes a smaller value while the Undo link shares the line.
pub fn last_line(text: &str, ms_ago: i64, max: usize) -> String {
    // keep the time visible: long item text is shortened instead of the tail being elided
    let short: String = if text.chars().count() > max {
        text.chars()
            .take(max - 1)
            .collect::<String>()
            .trim_end()
            .to_string()
            + "\u{2026}"
    } else {
        text.to_string()
    };
    format!("Last {}, {}", short, relative(ms_ago))
}

#[cfg(test)]
mod tests {
    use super::*;
    const MIN: i64 = 60_000;
    const HOUR: i64 = 60 * MIN;
    const DAY: i64 = 24 * HOUR;

    #[test]
    fn wording() {
        assert_eq!(relative(0), "just now");
        assert_eq!(relative(-5), "just now");
        assert_eq!(relative(59_000), "just now");
        assert_eq!(relative(MIN), "1 min ago");
        assert_eq!(relative(59 * MIN), "59 min ago");
        assert_eq!(relative(HOUR), "1 h ago");
        assert_eq!(relative(23 * HOUR), "23 h ago");
        assert_eq!(relative(DAY), "yesterday");
        assert_eq!(relative(2 * DAY), "2 days ago");
        assert_eq!(relative(13 * DAY), "13 days ago");
        assert_eq!(relative(14 * DAY), "2 weeks ago");
        assert_eq!(relative(60 * DAY), "2 months ago");
    }

    #[test]
    fn last_line_reads_naturally() {
        assert_eq!(
            last_line("booked the dentist", 2 * DAY, 22),
            "Last booked the dentist, 2 days ago"
        );
        assert_eq!(
            last_line("write the long report for the quarterly review", 0, 22),
            "Last write the long report\u{2026}, just now"
        );
    }
}

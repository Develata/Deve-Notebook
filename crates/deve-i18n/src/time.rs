use crate::{Context, Locale, msg::time};

impl Context {
    /// Gregorian date of a Unix millisecond timestamp at the supplied offset
    /// in seconds east of UTC. The caller supplies the offset at that instant.
    pub fn date(self, at_ms: u64, offset_seconds: i32) -> String {
        let seconds = (at_ms / 1000) as i64 + i64::from(offset_seconds);
        // Hinnant's civil_from_days as in apps/deve/src/cli/read.rs, with
        // Euclidean division for local dates before the Unix epoch.
        let days = seconds.div_euclid(86_400) + 719_468;
        let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
        let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
        let day = day - (365 * year + year / 4 - year / 100);
        let month = (5 * day + 2) / 153;
        let date = day - (153 * month + 2) / 5 + 1;
        let year = era * 400 + year + i64::from(month >= 10);
        let month = if month < 10 { month + 3 } else { month - 9 };
        match self.locale {
            Locale::En => format!("{year:04}-{month:02}-{date:02}"),
            Locale::ZhCn => format!("{year}年{month}月{date}日"),
        }
    }

    /// Elapsed whole minutes, hours or days, or a local date a week away.
    /// Both times are Unix milliseconds. The offset is the one for [Self::date].
    pub fn relative(self, now_ms: u64, at_ms: u64, offset_seconds: i32) -> String {
        let future = at_ms > now_ms;
        let minutes = at_ms.abs_diff(now_ms) / 60_000;
        match minutes {
            0 if future => time::soon(self).into(),
            0 => time::now(self).into(),
            1..60 if future => time::minutes_ahead(self, minutes),
            1..60 => time::minutes_ago(self, minutes),
            60..1440 if future => time::hours_ahead(self, minutes / 60),
            60..1440 => time::hours_ago(self, minutes / 60),
            1440..10080 if future => time::days_ahead(self, minutes / 1440),
            1440..10080 => time::days_ago(self, minutes / 1440),
            _ => self.date(at_ms, offset_seconds),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Platform;

    const EN: Context = Context {
        locale: Locale::En,
        platform: Platform::Windows,
    };
    const ZH: Context = Context {
        locale: Locale::ZhCn,
        ..EN
    };
    const NEW_YEAR: u64 = 1_735_689_600_000;

    #[test]
    fn offset_can_change_the_day_and_year() {
        assert_eq!(EN.date(0, -1), "1969-12-31");
        assert_eq!(EN.date(NEW_YEAR - 1, 0), "2024-12-31");
        assert_eq!(EN.date(NEW_YEAR, 0), "2025-01-01");
        assert_eq!(ZH.date(NEW_YEAR - 1, 8 * 3600), "2025年1月1日");
        assert_eq!(ZH.date(NEW_YEAR, -8 * 3600), "2024年12月31日");
        assert_eq!(EN.date(1_709_164_800_000, 0), "2024-02-29");
        assert_eq!(EN.date(4_107_542_400_000, 0), "2100-03-01");
        assert_eq!(EN.relative(0, u64::MAX, 3600), EN.date(u64::MAX, 3600));
    }

    #[test]
    fn relative_time_on_both_sides_of_every_boundary() {
        let now = NEW_YEAR;
        assert_eq!(EN.relative(now, now, 0), "Just now");
        for (delta, past, future) in [
            (1, "Just now", "In less than a minute"),
            (59_999, "Just now", "In less than a minute"),
            (60_000, "1 min ago", "In 1 min"),
            (3_599_999, "59 min ago", "In 59 min"),
            (3_600_000, "1 hr ago", "In 1 hr"),
            (86_399_999, "23 hr ago", "In 23 hr"),
            (86_400_000, "1 day ago", "In 1 day"),
            (172_800_000, "2 days ago", "In 2 days"),
            (604_799_999, "6 days ago", "In 6 days"),
            (604_800_000, "2024-12-24", "2025-01-07"),
        ] {
            assert_eq!(EN.relative(now, now - delta, -1), past);
            assert_eq!(EN.relative(now, now + delta, -1), future);
        }
        assert_eq!(ZH.relative(now, now - 120_000, 0), "2 分钟前");
        assert_eq!(ZH.relative(now, now + 3_600_000, 0), "1 小时后");
        assert_eq!(ZH.relative(now, now + 86_400_000, 0), "1 天后");
        assert_eq!(ZH.relative(now, now - 604_800_000, 0), "2024年12月25日");
    }
}

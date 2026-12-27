use super::*;
use toml::{Table, Value};

fn catalogue(locale: Locale) -> Table {
    toml::from_str(match locale {
        Locale::En => include_str!("../locales/en.toml"),
        Locale::ZhCn => include_str!("../locales/zh-CN.toml"),
    })
    .unwrap()
}

fn template(value: &Value, platform: Platform, count: u64) -> &str {
    if let Some(s) = value.as_str() {
        return s;
    }
    let table = value.as_table().unwrap();
    let key = if table.contains_key("other") {
        if count == 1 && table.contains_key("one") {
            "one"
        } else {
            "other"
        }
    } else {
        match platform {
            Platform::Macos => "macos",
            Platform::Windows => "windows",
            Platform::Linux => "linux",
        }
    };
    table[key].as_str().unwrap()
}

#[test]
fn every_message_inserts_only_the_supplied_values_once() {
    for locale in [Locale::En, Locale::ZhCn] {
        let catalogue = catalogue(locale);
        for platform in [Platform::Macos, Platform::Windows, Platform::Linux] {
            let ctx = Context { locale, platform };
            for sample in ["{count}{name}", "📗", ""] {
                for count in [0, 1, 2, 1000] {
                    let mut remaining: std::collections::BTreeSet<_> =
                        catalogue.keys().map(String::as_str).collect();
                    examples(ctx, sample, count, |key, rendered| {
                        assert!(remaining.remove(key), "{key}");
                        let mut parts = template(&catalogue[key], platform, count).split('{');
                        let mut expected = parts.next().unwrap().to_owned();
                        for part in parts {
                            let (name, rest) = part.split_once('}').unwrap();
                            if name == "count" {
                                expected.push_str(&ctx.number(count));
                            } else {
                                expected.push_str(sample);
                            }
                            expected.push_str(rest);
                        }
                        assert_eq!(rendered, expected, "{key} {ctx:?}");
                    });
                    assert!(remaining.is_empty());
                }
            }
        }
    }
}

#[test]
fn only_one_takes_the_english_singular() {
    let ctx = Context {
        locale: Locale::En,
        platform: Platform::Linux,
    };
    for (count, text) in [
        (0, "0 days ago"),
        (1, "1 day ago"),
        (2, "2 days ago"),
        (1000, "1,000 days ago"),
    ] {
        assert_eq!(msg::time::days_ago(ctx, count), text);
    }
    assert_eq!(ctx.number(u64::MAX), "18,446,744,073,709,551,615");
}

#[test]
#[ignore = "print the bilingual catalogue for human review"]
fn print_catalogues() {
    let en = catalogue(Locale::En);
    let zh = catalogue(Locale::ZhCn);
    println!("| Key | English | 简体中文 |");
    println!("|---|---|---|");
    for (key, value) in &en {
        let row = |form: &str, left: &Value, right: &Value| {
            let cell = |v: &Value| {
                v.as_str()
                    .unwrap()
                    .replace('|', "\\|")
                    .replace('\n', "<br>")
            };
            println!("| `{key}{form}` | {} | {} |", cell(left), cell(right));
        };
        if let Some(forms) = value.as_table() {
            for (form, left) in forms {
                let right = if form == "one" { "other" } else { form };
                row(&format!(".{form}"), left, &zh[key][right]);
            }
        } else {
            row("", value, &zh[key]);
        }
    }
}

#[test]
fn locale_follows_the_setting_then_the_first_supported_language() {
    use Locale::*;
    for name in ["zh-Hans-CN", "zh_CN.UTF-8", "zh-CN", "ZH-hAnS", "zh-SG"] {
        assert_eq!(Locale::choose(None, &["fr-FR", name, "en"]), ZhCn, "{name}");
        assert_eq!(Locale::choose(Some(En), &[name]), En);
        assert_eq!(Locale::choose(None, &["en_GB", name]), En);
    }
    assert_eq!(Locale::choose(None, &[]), En);
    assert_eq!(Locale::choose(Some(ZhCn), &["en-US"]), ZhCn);
    assert_eq!(Locale::choose(None, &["ja", "de"]), En);
}

#[test]
fn traditional_chinese_does_not_select_simplified() {
    for name in ["zh-Hant", "zh-TW", "zh-Hant-CN", "zh_HK", "zh", "zh-CNish"] {
        assert_eq!(Locale::choose(None, &[name]), Locale::En, "{name}");
    }
}

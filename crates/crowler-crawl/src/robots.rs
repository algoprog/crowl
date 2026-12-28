//! robots.txt, as RFC 9309 says to read it: the group for Crowler or else the one for all, the longest rule wins.

use std::time::Duration;

use url::Url;

use crate::address::{decoded, glob};

#[derive(Clone, Debug, Default)]
pub struct Robots {
    rules: Vec<(bool, String)>,
    pub delay: Option<Duration>,
    pub sitemaps: Vec<String>,
}

impl Robots {
    /// `agent` is the first word of the name Crowler gives itself: "crowler".
    pub fn parse(text: &str, agent: &str) -> Robots {
        let agent = agent.to_lowercase();
        let (mut mine, mut all) = (Group::default(), Group::default());
        let mut sitemaps = vec![];
        let (mut names, mut in_rules): (Vec<String>, bool) = (vec![], false);
        for line in text.trim_start_matches('\u{feff}').lines() {
            let Some((key, value)) = line.split('#').next().unwrap_or("").split_once(':') else { continue };
            let value = value.trim();
            let key = key.trim().to_lowercase();
            match key.as_str() {
                "sitemap" => {
                    // the address has a colon of its own, and may have a "#" too
                    sitemaps.push(line.split_once(':').map_or("", |(_, v)| v).trim().to_string());
                    continue;
                }
                "user-agent" => {
                    if in_rules {
                        names.clear();
                        in_rules = false;
                    }
                    names.push(value.split(['/', ' ']).next().unwrap_or("").to_lowercase());
                    continue;
                }
                _ => in_rules = true,
            }
            for (group, _) in [(&mut mine, &agent[..]), (&mut all, "*")].into_iter().filter(|(_, n)| names.iter().any(|m| m == n)) {
                group.named = true;
                match key.as_str() {
                    "allow" | "disallow" if !value.is_empty() => group.rules.push((key == "allow", decoded(value))),
                    "crawl-delay" => group.delay = value.parse::<f32>().ok().filter(|s| *s >= 0.0).map(|s| Duration::from_secs_f32(s.min(86_400.0))),
                    _ => {}
                }
            }
        }
        let g = if mine.named { mine } else { all };
        Robots { rules: g.rules, delay: g.delay, sitemaps }
    }

    pub fn allows(&self, u: &Url) -> bool {
        let path = decoded(&u[url::Position::BeforePath..url::Position::AfterQuery]);
        if path == "/robots.txt" {
            return true;
        }
        let fits = |p: &str| match p.strip_suffix('$') {
            Some(p) => glob(p.as_bytes(), path.as_bytes()),
            None => glob(format!("{p}*").as_bytes(), path.as_bytes()),
        };
        self.rules.iter().filter(|(_, p)| fits(p)).max_by_key(|(allow, p)| (p.len(), *allow)).is_none_or(|(allow, _)| *allow)
    }
}

#[derive(Default)]
struct Group {
    named: bool,
    rules: Vec<(bool, String)>,
    delay: Option<Duration>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(r: &Robots, path: &str) -> bool {
        r.allows(&Url::parse(&format!("https://a.example{path}")).unwrap())
    }

    #[test]
    fn the_longest_rule_wins() {
        let r = Robots::parse("User-agent: *\nDisallow: /private/ # not here\nAllow: /private/open\nDisallow: /*.php$\nCrawl-delay: 2.5\nSitemap: https://a.example/map.xml\n", "crowler");
        assert!(ok(&r, "/") && !ok(&r, "/private/x") && ok(&r, "/private/open/1") && !ok(&r, "/a/b.php") && ok(&r, "/a/b.php5"));
        assert_eq!((r.delay, r.sitemaps), (Some(Duration::from_millis(2500)), vec!["https://a.example/map.xml".to_string()]));
    }

    #[test]
    fn its_own_group_before_the_one_for_all() {
        let r = Robots::parse("User-agent: *\nDisallow: /\n\nUser-agent: OtherBot\nUser-agent: Crowler/1.0\nDisallow: /slow\n", "crowler");
        assert!(ok(&r, "/a") && !ok(&r, "/slow/1"));
        assert!(!ok(&Robots::parse("User-agent: *\nDisallow: /", "crowler"), "/a"));
        // an empty rule forbids nothing, and no file or a web page in its place does not either
        assert!(ok(&Robots::parse("User-agent: *\nDisallow:", "crowler"), "/a") && ok(&Robots::parse("", "crowler"), "/a") && ok(&Robots::parse("<html>not: found</html>", "crowler"), "/a"));
    }

    #[test]
    fn letters_with_accents_match_either_way() {
        let r = Robots::parse("User-agent: *\nDisallow: /über", "crowler");
        assert!(!ok(&r, "/%C3%BCber/uns"));
    }
}

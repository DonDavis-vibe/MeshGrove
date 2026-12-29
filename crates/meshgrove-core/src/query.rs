//! Library search syntax: `drache "castle tower" ext:3mf tag:pirat list:markt is:unprinted passt:"Kobra S1"`.
//! Plain words must all appear (case-insensitive) in the file name, its folder path or its note.
//! `tag:garten,werkstatt` asks for one of several tags; a comma in quotes belongs to the name.

use crate::formats::Kind;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    /// Lower-case words or quoted phrases.
    pub terms: Vec<String>,
    /// From `ext:`/`typ:`/`type:`; empty means any kind.
    pub kinds: Vec<Kind>,
    /// From `tag:`, lower-case: one group per `tag:`, of which one tag is enough (`tag:a,b`);
    /// every group must match.
    pub tags: Vec<Vec<String>>,
    /// From `list:`/`liste:`, lower-case list names.
    pub lists: Vec<String>,
    /// From `is:`.
    pub marks: Vec<Mark>,
    /// From `fits:`/`passt:`, lower-case printer names: fits on all of them.
    pub fits: Vec<String>,
}

/// `is:` filters on the user's own marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Favorite,
    /// Printed at least once.
    Printed,
    /// Never printed successfully.
    Unprinted,
    /// The newest print failed.
    Failed,
    /// Fits on none of the user's printers.
    TooBig,
    /// Something may make printing fail: mesh holes, suspicious size, too big for every printer.
    Problem,
    /// Waiting in the inbox.
    New,
    /// Models and G-code without any tag.
    Untagged,
}

impl Mark {
    fn parse(value: &str) -> Option<Mark> {
        Some(match value {
            "fav" | "favorite" | "favourite" | "favorit" | "favoriten" => Mark::Favorite,
            "printed" | "gedruckt" => Mark::Printed,
            "unprinted" | "ungedruckt" => Mark::Unprinted,
            "failed" | "fehlgeschlagen" => Mark::Failed,
            "toobig" | "too-big" | "zugross" | "zugroß" | "zu-gross" | "zu-groß" => Mark::TooBig,
            "problem" | "problems" | "probleme" | "fehler" => Mark::Problem,
            "new" | "neu" | "inbox" | "eingang" => Mark::New,
            "untagged" | "ohne-tags" | "ohnetags" => Mark::Untagged,
            _ => return None,
        })
    }
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
            && self.kinds.is_empty()
            && self.tags.is_empty()
            && self.lists.is_empty()
            && self.marks.is_empty()
            && self.fits.is_empty()
    }
}

pub fn parse(input: &str) -> Query {
    let mut query = Query::default();
    for (token, parts) in tokens(input) {
        let lower = token.to_lowercase();
        if let Some((key, value)) = lower.split_once(':')
            && !value.is_empty()
        {
            match key {
                "ext" | "typ" | "type" => {
                    // Unknown types stay plain words, so they match nothing instead of everything.
                    let kind = Kind::from_file_name(&format!("x.{value}"));
                    if kind != Kind::Other {
                        if !query.kinds.contains(&kind) {
                            query.kinds.push(kind);
                        }
                        continue;
                    }
                }
                "tag" => {
                    // The first part still has the key in front.
                    let first = parts[0].split_once(':').map_or("", |(_, v)| v);
                    let group: Vec<String> = std::iter::once(first)
                        .chain(parts[1..].iter().map(String::as_str))
                        .map(str::to_lowercase)
                        .filter(|t| !t.is_empty())
                        .collect();
                    // Only commas: a word that matches nothing, like an unknown type.
                    if !group.is_empty() {
                        query.tags.push(group);
                        continue;
                    }
                }
                "list" | "liste" => {
                    query.lists.push(value.to_owned());
                    continue;
                }
                "fits" | "passt" => {
                    query.fits.push(value.to_owned());
                    continue;
                }
                "is" => {
                    if let Some(mark) = Mark::parse(value) {
                        if !query.marks.contains(&mark) {
                            query.marks.push(mark);
                        }
                        continue;
                    }
                }
                _ => {}
            }
        }
        query.terms.push(lower);
    }
    query
}

/// The search for files with these tags: all of them (`tag:a tag:b`) or one of them (`tag:a,b`);
/// names with spaces or commas in quotes.
pub fn tag_search(tags: &[String], any: bool) -> String {
    let name = |t: &String| if t.contains([' ', ',']) { format!("\"{t}\"") } else { t.clone() };
    if any {
        format!("tag:{}", tags.iter().map(name).collect::<Vec<_>>().join(","))
    } else {
        tags.iter().map(|t| format!("tag:{}", name(t))).collect::<Vec<_>>().join(" ")
    }
}

/// Splits on whitespace, keeping "quoted phrases" together. Each token comes with its parts
/// between the commas outside quotes (`tag:garten,"a,b"` → `tag:garten`, `a,b`).
fn tokens(input: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    let (mut current, mut parts, mut part) = (String::new(), Vec::new(), String::new());
    let mut quoted = false;
    for c in input.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut part));
                    out.push((std::mem::take(&mut current), std::mem::take(&mut parts)));
                }
            }
            c => {
                current.push(c);
                if c == ',' && !quoted {
                    parts.push(std::mem::take(&mut part));
                } else {
                    part.push(c);
                }
            }
        }
    }
    if !current.trim().is_empty() {
        parts.push(part);
        out.push((current, parts));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_phrases_and_filters() {
        let q = parse(r#"Drache  "Castle Tower" ext:3MF typ:stl tag:Pirat ext:xyz"#);
        assert_eq!(q.terms, ["drache", "castle tower", "ext:xyz"]);
        assert_eq!(q.kinds, [Kind::ThreeMf, Kind::Stl]);
        assert_eq!(q.tags, [["pirat"]]);
        assert!(parse("   ").is_empty());
        assert_eq!(parse("größe").terms, ["größe"]);
    }

    #[test]
    fn lists_and_marks() {
        let q = parse(r#"liste:"Weihnachts Markt" list:Geschenke is:FAV is:ungedruckt is:fav is:kaputt"#);
        assert_eq!(q.lists, ["weihnachts markt", "geschenke"]);
        assert_eq!(q.marks, [Mark::Favorite, Mark::Unprinted]);
        assert_eq!(q.terms, ["is:kaputt"], "unknown marks stay words");
        assert!(!parse("is:printed").is_empty());
    }

    #[test]
    fn a_comma_between_tags_makes_one_of_them_enough() {
        let q = parse(r#"tag:Garten,Werkstatt tag:deko tag:"Castle Tower",Burg tag:"a,b" tag:x,,y, tag:, drache,ork"#);
        let groups: Vec<Vec<&str>> =
            vec![vec!["garten", "werkstatt"], vec!["deko"], vec!["castle tower", "burg"], vec!["a,b"], vec!["x", "y"]];
        assert_eq!(q.tags, groups);
        assert_eq!(q.terms, ["tag:,", "drache,ork"], "only commas, and commas in words, stay as they were");
        assert_eq!(parse(r#""castle, tower""#).terms, ["castle, tower"]);
    }

    #[test]
    fn tag_searches_read_back_as_they_were_meant() {
        let tags = ["Garten".to_owned(), "to print".to_owned(), "a,b".to_owned()];
        assert_eq!(tag_search(&tags, false), r#"tag:Garten tag:"to print" tag:"a,b""#);
        assert_eq!(tag_search(&tags, true), r#"tag:Garten,"to print","a,b""#);
        assert_eq!(parse(&tag_search(&tags, false)).tags, [["garten"], ["to print"], ["a,b"]]);
        assert_eq!(parse(&tag_search(&tags, true)).tags, [["garten", "to print", "a,b"]]);
    }

    #[test]
    fn printer_filters() {
        let q = parse(r#"passt:"Kobra S1" fits:a1 is:zugroß is:TooBig is:neu is:ohne-tags"#);
        assert_eq!(q.fits, ["kobra s1", "a1"]);
        assert_eq!(q.marks, [Mark::TooBig, Mark::New, Mark::Untagged]);
        assert!(!parse("is:zugross").is_empty());
    }
}

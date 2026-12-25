//! Web addresses written out in a reply, made links.
use super::*;

/// The http and https addresses in `text`. The punctuation of the sentence around one is not part of it, and neither is
/// a closing parenthesis it did not open.
fn addresses(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    use std::sync::LazyLock;
    static ADDRESS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r#"(?i)\bhttps?://[^\s<>"`]+"#).expect("valid pattern"));
    ADDRESS.find_iter(text).filter_map(|m| {
        let mut address = m.as_str();
        while let Some(last) = address.chars().next_back() {
            let count = |c| address.matches(c).count();
            let extra = match last {
                ')' => count(')') > count('('),
                ']' => count(']') > count('['),
                _ => ".,;:!?'*_~".contains(last),
            };
            if !extra {
                break;
            }
            address = &address[..address.len() - last.len_utf8()];
        }
        let host = address.split_once("://").map_or("", |(_, rest)| rest);
        host.starts_with(|c: char| c.is_alphanumeric() || c == '[').then(|| m.start()..m.start() + address.len())
    })
}

impl Paragraph {
    /// Make the web addresses written out in the text links, as a markdown link is.
    pub(super) fn link_addresses(&mut self) {
        let found: Vec<_> = addresses(&self.body)
            .filter(|a| !self.links.iter().any(|(l, _)| l.start < a.end && a.start < l.end))
            .collect();
        if found.is_empty() {
            return;
        }
        let code = std::mem::take(&mut self.inline_code);
        let mut start = 0;
        for (i, run) in std::mem::take(&mut self.runs).into_iter().enumerate() {
            let end = start + run.len;
            // cut the run where an address starts or ends, so that only the address takes the link's colour
            let mut cuts = vec![start, end];
            cuts.extend(found.iter().flat_map(|a| [a.start, a.end]).filter(|at| (start + 1..end).contains(at)));
            cuts.sort_unstable();
            for cut in cuts.windows(2) {
                let mut part = TextRun { len: cut[1] - cut[0], ..run.clone() };
                if found.iter().any(|a| a.contains(&cut[0])) {
                    part.color = rgb(ACCENT).into();
                }
                if code.contains(&i) {
                    self.inline_code.push(self.runs.len());
                }
                self.runs.push(part);
            }
            start = end;
        }
        self.links.extend(found.into_iter().map(|a| (a.clone(), self.body[a].to_owned())));
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Block, blocks};

    #[test]
    fn written_out_addresses_are_links_without_the_punctuation_around_them() {
        let links = |source: &str| match blocks(source).remove(0) {
            Block::Text(p) => {
                assert_eq!(p.runs.iter().map(|r| r.len).sum::<usize>(), p.body.len(), "{source}");
                assert!(p.links.iter().all(|(at, href)| p.body[at.clone()] == **href), "{source}");
                p.links.into_iter().map(|(_, href)| href).collect::<Vec<_>>()
            }
            _ => panic!("{source}"),
        };
        for (source, found) in [
            ("Open http://127.0.0.1:8770.", "http://127.0.0.1:8770"),
            ("Open `http://127.0.0.1:8770/` now", "http://127.0.0.1:8770/"),
            ("**https://example.org/a_b_c?x=1&y=2**", "https://example.org/a_b_c?x=1&y=2"),
            ("(see https://example.org/a_(b))", "https://example.org/a_(b)"),
            ("<https://example.org>", "https://example.org"),
        ] {
            assert_eq!(links(source), [found], "{source}");
        }
        assert!(links("Use http:// or ftp://example.org").is_empty());
        let Block::Text(item) = blocks("- see https://example.org.").remove(0) else { panic!() };
        let (_, _, item) = item.split_marker();
        assert_eq!(&item.body[item.links[0].0.clone()], "https://example.org", "in a list item, beside its marker");
        let Block::Text(p) = blocks("[https://a.example](https://b.example)").remove(0) else { panic!() };
        assert_eq!(p.links, [(0..17, "https://b.example".to_owned())], "a markdown link keeps its own address");
    }

    #[test]
    fn an_address_beside_inline_code_keeps_the_code_marked() {
        let Block::Text(p) = blocks("At https://example.org run `peer`, or `curl https://example.org/x`").remove(0)
        else {
            panic!()
        };
        let mut at = 0;
        let runs: Vec<_> = p.runs.iter().map(|r| (at, at += r.len).0).zip(&p.runs).collect();
        let code: String = p.inline_code.iter().map(|&i| &p.body[runs[i].0..runs[i].0 + runs[i].1.len]).collect();
        assert_eq!(code, "peercurl https://example.org/x");
        assert_eq!(p.links.len(), 2);
    }
}

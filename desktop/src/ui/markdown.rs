// Text from the model is always painted as text. Inline images keep their alt text.
use super::{shell::*, *};
use basalt_desktop::entry::{Suggestion, suggestion};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    rc::Rc,
};

pub fn split<'a>(reasoning: &'a str, content: &'a str) -> (&'a str, &'a str, bool) {
    if !reasoning.is_empty() {
        return (reasoning, content, !content.is_empty());
    }
    if let Some(rest) = content.trim_start().strip_prefix("<think>") {
        return match rest.split_once("</think>") {
            Some((thought, body)) => (thought.trim(), body.trim_start(), true),
            None => (rest.trim(), "", false),
        };
    }
    ("", content, true)
}

#[derive(Default)]
struct Format {
    bold: usize,
    italic: usize,
    strike: usize,
    quote: usize,
    lists: Vec<Option<u64>>,
    link: Option<String>,
    image: usize,
}
#[derive(Clone, Default)]
struct Paragraph {
    body: String,
    runs: Vec<TextRun>,
    links: Vec<(Range<usize>, String)>,
    inline_code: Vec<usize>,
    depth: usize,
    quote: bool,
}
impl Paragraph {
    fn add(&mut self, s: &str, fmt: &Format, code: bool) {
        if s.is_empty() {
            return;
        }
        let start = self.body.len();
        self.body.push_str(s);
        let mut face = font(if code { "Geist Mono" } else { "Geist" });
        if fmt.bold > 0 {
            face.weight = FontWeight::SEMIBOLD
        }
        if fmt.italic > 0 {
            face.style = FontStyle::Italic
        }
        self.quote = fmt.quote > 0;
        self.depth = fmt.lists.len().saturating_sub(1);
        let color = if let Some(link) = &fmt.link {
            self.links.push((start..self.body.len(), link.clone()));
            ACCENT
        } else if self.quote {
            SOFT
        } else {
            FG
        };
        self.runs.push(TextRun {
            len: s.len(),
            font: face,
            color: rgb(color).into(),
            background_color: code.then(|| rgb(HOVER).into()),
            underline: None,
            strikethrough: (fmt.strike > 0).then(StrikethroughStyle::default),
        })
    }
    /// Make the web addresses written out in the text links, as a markdown link is.
    fn link_addresses(&mut self) {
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
    fn view(self, id: String, compact: bool) -> Div {
        let d = div()
            .text_size(px(if compact { 14. } else { 15. }))
            .line_height(px(if compact { 21.7 } else { 24. }))
            .min_w_0()
            .ml(px(18. * self.depth as f32))
            .when(self.quote, |d| d.pl(px(12.)).border_l_2().border_color(rgb(HOVER)));
        if compact && !self.inline_code.is_empty() {
            return d.child(InlineParagraph { text: self, id });
        }
        let styled = StyledText::new(self.body).with_runs(self.runs);
        if self.links.is_empty() {
            return d.child(styled);
        }
        let (ranges, links): (Vec<_>, Vec<_>) = self.links.into_iter().unzip();
        d.child(
            InteractiveText::new(SharedString::from(id), styled)
                .on_click(ranges, move |i, _, cx| cx.open_url(&links[i])),
        )
    }
}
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
// A GPUI text run shares its paragraph's font size. Inline code needs a smaller
// face and horizontal padding that participate in the same wrapping decisions.
struct InlineParagraph {
    text: Paragraph,
    id: String,
}

const LEADING: Pixels = px(21.7);
const PAD: Pixels = px(6.);

struct InlineGlyph {
    bytes: Range<usize>,
    run: usize,
    width: Pixels,
    break_after: bool,
    space: bool,
    newline: bool,
    /// Closing punctuation never starts a row: it goes with the text before it.
    closing: bool,
}

/// Punctuation that closes what came before it: line breaking forbids a row to begin with it.
fn closing(cluster: &str) -> bool {
    use unicode_linebreak::{BreakClass, break_property};
    cluster.chars().next().is_some_and(|c| {
        matches!(
            break_property(c as u32),
            BreakClass::ClosePunctuation
                | BreakClass::CloseParenthesis
                | BreakClass::Exclamation
                | BreakClass::InfixSeparator
        )
    })
}

fn rows(glyphs: &[InlineGlyph], width: Pixels) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    let (mut start, mut next) = (0, 0);
    let mut x = px(0.);
    let mut boundary = None;
    while next < glyphs.len() {
        let glyph = &glyphs[next];
        if glyph.newline {
            rows.push(start..next);
            next += 1;
            start = next;
            x = px(0.);
            boundary = None;
            continue;
        }
        if !glyph.space && next > start && x + glyph.width > width {
            let mut end = boundary.take().unwrap_or(next);
            while end > start + 1 && glyphs.get(end).is_some_and(|g| g.closing) {
                end -= 1;
            }
            rows.push(start..end);
            start = end;
            next = end;
            x = px(0.);
            continue;
        }
        x += glyph.width;
        next += 1;
        if glyph.break_after {
            boundary = Some(next);
        }
    }
    rows.push(start..next);
    rows
}

impl InlineParagraph {
    fn code(&self, index: usize) -> bool {
        self.text.inline_code.binary_search(&index).is_ok()
    }

    fn glyphs(&self, window: &Window) -> Vec<InlineGlyph> {
        use unicode_segmentation::UnicodeSegmentation;
        let mut glyphs = vec![];
        let mut breaks = unicode_linebreak::linebreaks(&self.text.body).map(|(i, _)| i).peekable();
        let mut offset = 0;
        for (run, style) in self.text.runs.iter().enumerate() {
            let code = self.code(run);
            let end = offset + style.len;
            let content = &self.text.body[offset..end];
            if content == "\n" {
                glyphs.push(InlineGlyph {
                    bytes: offset..end,
                    run,
                    width: px(0.),
                    break_after: true,
                    space: false,
                    newline: true,
                    closing: false,
                });
                offset = end;
                continue;
            }
            let mut style = style.clone();
            if code {
                style.font.weight = FontWeight::NORMAL
            }
            let shape = window.text_system().shape_line(
                content.replace('\n', " ").into(),
                px(if code { 13. } else { 14. }),
                &[style],
                None,
            );
            let mut positions = shape.runs.iter().flat_map(|r| r.glyphs.iter()).peekable();
            let mut left = px(0.);
            for (i, cluster) in content.grapheme_indices(true) {
                let stop = i + cluster.len();
                while positions.next_if(|g| g.index < stop).is_some() {}
                let right = positions.peek().map_or(shape.width, |g| g.position.x);
                let mut width = right - left;
                left = right;
                if code && i == 0 {
                    width += PAD;
                }
                if code && stop == content.len() {
                    width += PAD;
                }
                let bytes = offset + i..offset + stop;
                while breaks.next_if(|b| *b < bytes.end).is_some() {}
                let break_after = breaks.next_if_eq(&bytes.end).is_some();
                glyphs.push(InlineGlyph {
                    bytes,
                    run,
                    width,
                    break_after,
                    space: cluster == " ",
                    newline: cluster == "\n",
                    closing: closing(cluster),
                });
            }
            offset = end;
        }
        glyphs
    }
}

impl Element for InlineParagraph {
    type RequestLayoutState = Arc<Vec<InlineGlyph>>;
    type PrepaintState = Vec<AnyElement>;
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let glyphs = Arc::new(self.glyphs(window));
        let measure = glyphs.clone();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let layout = window.request_measured_layout(style, move |known, available, _, _| {
            let width = known.width.unwrap_or_else(|| match available.width {
                AvailableSpace::Definite(width) => width,
                _ => measure.iter().fold(px(0.), |sum, g| sum + g.width),
            });
            size(width, LEADING * rows(&measure, width).len())
        });
        (layout, glyphs)
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        glyphs: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let mut elements = vec![];
        for (i, row) in rows(glyphs, bounds.size.width).into_iter().enumerate() {
            let mut origin = bounds.origin + point(px(0.), LEADING * i);
            let mut at = row.start;
            while at < row.end {
                let run = glyphs[at].run;
                let start = glyphs[at].bytes.start;
                let first = at == 0 || glyphs[at - 1].run != run;
                let mut width = px(0.);
                while at < row.end && glyphs[at].run == run {
                    width += glyphs[at].width;
                    at += 1;
                }
                let end = glyphs[at - 1].bytes.end;
                let mut style = self.text.runs[run].clone();
                let code = self.code(run);
                style.len = end - start;
                style.background_color = None;
                if code {
                    style.font.weight = FontWeight::NORMAL;
                }
                if style.color == rgb(FG).into() {
                    style.color = rgb(0xe9eaec).into();
                }
                let text = StyledText::new(self.text.body[start..end].to_owned()).with_runs(vec![style]);
                let mut part = div()
                    .w(width)
                    .whitespace_nowrap()
                    .text_size(px(if code { 13. } else { 14. }))
                    .line_height(LEADING)
                    .when(code, |d| {
                        d.rounded(px(5.)).bg(rgb(CARD)).h(px(19.)).line_height(px(19.)).when(first, |d| d.pl(PAD))
                    })
                    .child(text)
                    .into_any_element();
                if let Some((_, href)) = self.text.links.iter().find(|(range, _)| range.contains(&start)) {
                    let href = href.clone();
                    part = div()
                        .id(SharedString::from(format!("{}-{start}", self.id)))
                        .cursor_pointer()
                        .child(part)
                        .on_click(move |_, _, cx| cx.open_url(&href))
                        .into_any_element();
                }
                let pos = if code { origin + point(px(0.), px(1.5)) } else { origin };
                part.prepaint_as_root(
                    pos,
                    size(AvailableSpace::Definite(width), AvailableSpace::Definite(LEADING)),
                    window,
                    cx,
                );
                elements.push(part);
                origin.x += width;
            }
        }
        elements
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        elements: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for element in elements {
            element.paint(window, cx);
        }
    }
}

#[derive(Clone)]
enum Block {
    Text(Paragraph),
    Code(Rc<Code>),
    Rule,
    Row(Vec<Paragraph>, bool),
}
/// A code block, with what its text means worked out once.
struct Code {
    lang: String,
    raw: String,
    config: Option<Suggestion>,
    lines: Lines,
}
impl Code {
    fn new(lang: String, raw: String, config: Option<Suggestion>) -> Self {
        Self { lines: Lines::new(&raw), lang, raw, config }
    }
}

/// Long text of one style in pieces of whole lines, so that only the pieces on screen are laid out.
#[derive(Clone)]
struct Lines(Rc<[SharedString]>);

const PIECE: usize = 40;

impl Lines {
    fn new(source: &str) -> Self {
        let mut pieces = vec![];
        let mut rest = source;
        while let Some((end, _)) = rest.match_indices('\n').nth(PIECE - 1) {
            pieces.push(rest[..end].to_owned().into());
            rest = &rest[end + 1..];
        }
        pieces.push(rest.to_owned().into());
        Self(pieces.into())
    }
    fn view(&self, heights: &rows::Heights, width: f32, line: impl Fn(SharedString) -> Div + 'static) -> rows::Rows {
        let pieces = self.0.clone();
        rows::measured(heights, width, self.0.iter().map(hash).collect::<Vec<_>>().into_iter(), move |i, _, _| {
            line(pieces[i].clone()).into_any_element()
        })
    }
}

fn hash(value: impl Hash) -> u64 {
    let mut state = DefaultHasher::new();
    value.hash(&mut state);
    state.finish()
}

impl Paragraph {
    fn hash(&self, state: &mut DefaultHasher) {
        (&self.body, &self.inline_code, self.depth, self.quote).hash(state);
        for run in &self.runs {
            (run.len, run.font.weight == FontWeight::SEMIBOLD, run.font.style == FontStyle::Italic).hash(state);
        }
    }
}
impl Block {
    /// Names what the block's height depends on besides the width.
    fn key(&self) -> u64 {
        let mut state = DefaultHasher::new();
        std::mem::discriminant(self).hash(&mut state);
        match self {
            Self::Text(p) => p.hash(&mut state),
            Self::Code(code) => (&code.raw, &code.lang).hash(&mut state),
            Self::Rule => {}
            Self::Row(cells, header) => {
                header.hash(&mut state);
                cells.iter().for_each(|p| p.hash(&mut state));
            }
        }
        state.finish()
    }
}
fn flush(out: &mut Vec<Block>, line: &mut Paragraph) {
    if !line.body.is_empty() {
        line.link_addresses();
        out.push(Block::Text(std::mem::take(line)))
    }
}
fn blocks(source: &str) -> Vec<Block> {
    let mut out = Vec::new();
    parse_into(source, &mut out);
    out
}

// A blank line inside an unfinished list or code fence is still part of that
// block. Use the parser's top-level boundaries instead of matching delimiters.
fn parse_into(source: &str, out: &mut Vec<Block>) -> (usize, usize) {
    tally("markdown parses", 1);
    let mut settled = (0, out.len());
    let mut depth = 0usize;
    let mut fmt = Format::default();
    let mut line = Paragraph::default();
    let mut code: Option<(String, String)> = None;
    let mut cells = Vec::new();
    let opt = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for (event, range) in Parser::new_ext(source, opt).into_offset_iter() {
        match &event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth -= 1,
            _ => {}
        }
        let boundary = depth == 0 && matches!(event, Event::End(_) | Event::Rule);
        match event {
            Event::Start(tag) => match tag {
                Tag::Strong | Tag::Heading { .. } => fmt.bold += 1,
                Tag::Emphasis => fmt.italic += 1,
                Tag::Strikethrough => fmt.strike += 1,
                Tag::BlockQuote(_) => {
                    flush(out, &mut line);
                    fmt.quote += 1
                }
                Tag::Link { dest_url, .. } => {
                    let lower = dest_url.to_ascii_lowercase();
                    if fmt.image == 0 && (lower.starts_with("http://") || lower.starts_with("https://")) {
                        fmt.link = Some(dest_url.to_string())
                    }
                }
                Tag::Image { .. } => fmt.image += 1,
                Tag::CodeBlock(kind) => {
                    flush(out, &mut line);
                    let lang = match kind {
                        CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or_default().to_string(),
                        _ => String::new(),
                    };
                    code = Some((lang, String::new()));
                }
                Tag::List(start) => {
                    flush(out, &mut line);
                    fmt.lists.push(start)
                }
                Tag::Item => {
                    let marker = match fmt.lists.last_mut() {
                        Some(Some(n)) => {
                            let s = format!("{n}.  ");
                            *n = n.saturating_add(1);
                            s
                        }
                        _ => "•  ".into(),
                    };
                    line.add(&marker, &fmt, false)
                }
                Tag::TableHead => fmt.bold += 1,
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Heading(_) => {
                    fmt.bold -= 1;
                    flush(out, &mut line)
                }
                TagEnd::Strong => fmt.bold -= 1,
                TagEnd::Emphasis => fmt.italic -= 1,
                TagEnd::Strikethrough => fmt.strike -= 1,
                TagEnd::BlockQuote(_) => {
                    flush(out, &mut line);
                    fmt.quote -= 1
                }
                TagEnd::List(_) => {
                    fmt.lists.pop();
                }
                TagEnd::Link => fmt.link = None,
                TagEnd::Image => fmt.image -= 1,
                TagEnd::Paragraph | TagEnd::Item | TagEnd::HtmlBlock => flush(out, &mut line),
                TagEnd::TableCell => {
                    line.link_addresses();
                    cells.push(std::mem::take(&mut line))
                }
                TagEnd::TableHead | TagEnd::TableRow => {
                    let header = tag == TagEnd::TableHead;
                    if header {
                        fmt.bold -= 1
                    }
                    out.push(Block::Row(std::mem::take(&mut cells), header));
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, mut raw)) = code.take() {
                        if raw.ends_with('\n') {
                            raw.pop();
                        }
                        let config = suggestion(&raw);
                        out.push(Block::Code(Rc::new(Code::new(lang, raw, config))));
                    }
                }
                _ => {}
            },
            Event::Text(s) => {
                if let Some((_, raw)) = &mut code {
                    raw.push_str(&s)
                } else {
                    line.add(&s, &fmt, false)
                }
            }
            Event::Html(s) | Event::InlineHtml(s) => line.add(&s, &fmt, false),
            Event::Code(s) => {
                line.inline_code.push(line.runs.len());
                line.add(&s, &fmt, true);
            }
            Event::SoftBreak | Event::HardBreak => line.add("\n", &fmt, false),
            Event::Rule => {
                flush(out, &mut line);
                out.push(Block::Rule)
            }
            Event::TaskListMarker(done) => line.add(if done { "[x] " } else { "[ ] " }, &fmt, true),
            _ => {}
        }
        if boundary {
            let tail = &source[range.end..];
            let rest = if source[..range.end].ends_with('\n') {
                tail
            } else {
                let Some((end, rest)) = tail.split_once('\n') else { continue };
                if !end.trim().is_empty() {
                    continue;
                }
                rest
            };
            if let Some((blank, after)) = rest.split_once('\n')
                && blank.trim().is_empty()
            {
                settled = (source.len() - after.len(), out.len());
            }
        }
    }
    flush(out, &mut line);
    settled
}

#[derive(Default)]
pub(super) struct Parsed {
    source: String,
    content: Vec<Block>,
    keys: Vec<u64>,
    heights: rows::Heights,
    /// The heights inside the blocks that are long enough to be drawn in pieces, by block.
    inside: HashMap<usize, rows::Heights>,
    settled: (usize, usize),
    live: bool,
}

impl Parsed {
    fn update(&mut self, source: &str, live: bool) {
        if self.live == live && self.source == source {
            return;
        }
        // A complete parse at the end resolves references defined later in the
        // document. A replacement patch must never keep stale blocks.
        let (start, count) = if live && self.live && source.starts_with(&self.source) { self.settled } else { (0, 0) };
        self.content.truncate(count);
        let (bytes, blocks) = parse_into(&source[start..], &mut self.content);
        self.settled = (start + bytes, blocks);
        self.keys.truncate(count);
        self.keys.extend(self.content[count..].iter().map(Block::key));
        self.live = live;
        self.source.clear();
        self.source.push_str(source);
    }
    fn block(&mut self, i: usize, id: String, look: Look, cx: &Cx) -> Div {
        block(self.content[i].clone(), i, id, look, self.inside.entry(i).or_default(), cx)
    }
}
impl Desktop {
    /// The answer in turn `turn`. Its text is parsed when it changes, and only the blocks on screen are laid out.
    pub(super) fn reply_body(&self, salty: bool, turn: usize, source: &str, live: bool, width: f32, cx: &Cx) -> Div {
        let pane = usize::from(salty);
        let mut replies = self.streams[pane].replies.borrow_mut();
        let parsed = replies.entry(turn).or_default();
        parsed.update(source, live);
        let look = Look::of(&parsed.content, salty, width);
        let id = format!("reply-{}-{turn}", self.s.conv(salty).id);
        let keys = parsed.keys.iter().map(|key| hash((key, look.mixed)));
        let build = cx.processor(move |ui: &mut Desktop, i: usize, _, cx| {
            let mut replies = ui.streams[pane].replies.borrow_mut();
            match replies.get_mut(&turn).filter(|p| i < p.content.len()) {
                Some(parsed) => parsed.block(i, format!("{id}-{i}"), look, cx).into_any_element(),
                None => Empty.into_any_element(),
            }
        });
        col().w_full().min_w_0().child(rows::measured(&parsed.heights, width, keys, build).gap(look.gap()))
    }
}
/// The code card whose Copy was just clicked, and the timer that puts its label back.
#[derive(Default)]
pub(super) struct CodeCopied {
    pub(super) id: Option<String>,
    _timer: Option<Task<()>>,
}
impl Global for CodeCopied {}

/// A code block card: the code, then a bar with its label, Copy and, for a config suggestion, the button that opens it
/// in the config editor. Salty's suggest_config calls draw the same card for the block they would write, labelled
/// with that block.
pub(super) fn code_card(id: String, lang: String, raw: String, config: Option<Suggestion>, cx: &Cx) -> Div {
    card(id, Rc::new(Code::new(lang, raw, config)), None, cx)
}
fn card(id: String, code: Rc<Code>, inside: Option<(&rows::Heights, f32)>, cx: &Cx) -> Div {
    const INSET: f32 = 14.;
    let line = |s: SharedString| label(s, 13., 0xd7d9dc).font_family("Geist Mono").line_height(px(20.8));
    let body = if matches!(code.lang.as_str(), "diff" | "patch") {
        code_block(&code.raw)
    } else if let Some((heights, width)) = inside {
        div().px(px(INSET)).py(px(10.)).child(code.lines.view(heights, width - 2. * INSET, line))
    } else {
        line(code.raw.clone().into()).px(px(INSET)).py(px(10.))
    };
    let title = code.config.as_ref().map(|config| match config {
        Suggestion::Config(_) => "Use in the editor",
        Suggestion::Entry(_) | Suggestion::Edit(_) => "Save to config",
    });
    let copied = cx.try_global::<CodeCopied>().is_some_and(|c| c.id.as_deref() == Some(id.as_str()));
    let key = id.clone();
    let source = code.clone();
    let copy = compact_button(if copied { "Copied" } else { "Copy" }, false)
        .id(SharedString::from(format!("{id}-copy")))
        .cursor_pointer()
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(source.raw.clone()));
            // the button says Copied for a moment, like Copy image; a later copy of any card takes over
            let delay = cx.background_executor().timer(std::time::Duration::from_millis(1500));
            let mine = key.clone();
            let timer = cx.spawn(async move |this, cx| {
                delay.await;
                let _ = this.update(cx, |_, cx| {
                    if cx.global::<CodeCopied>().id.as_deref() == Some(mine.as_str()) {
                        cx.global_mut::<CodeCopied>().id = None;
                    }
                    cx.notify();
                });
            });
            cx.set_global(CodeCopied { id: Some(key.clone()), _timer: Some(timer) });
            cx.notify();
        }));
    let bar = row()
        .gap(px(8.))
        .px(px(10.))
        .py(px(8.))
        .bg(rgb(0x1c1d20))
        .when(code.config.is_some(), |d| d.measure("config-actions", cx))
        .child(label(code.lang.clone(), 12.5, 0x74777e).font_family("Geist Mono").min_w_0().flex_1().truncate())
        .child(div().flex_none().child(copy).when(code.config.is_some(), |d| d.measure("config-copy", cx)))
        .when_some(title, |d, title| {
            d.child(action(
                cx,
                SharedString::from(format!("{id}-review")),
                compact_button(title, true).measure("config-review", cx),
                move |s| {
                    if let Some(cfg) = &code.config {
                        s.review(cfg)
                    }
                },
            ))
        });
    col().flex_none().overflow_hidden().rounded(px(8.)).bg(rgb(CARD)).child(body).child(bar)
}
/// How the blocks of one text are drawn: a panel's smaller type, the gap that text with inline code needs, the width.
#[derive(Clone, Copy)]
struct Look {
    compact: bool,
    mixed: bool,
    width: Option<f32>,
}
impl Look {
    fn of(content: &[Block], compact: bool, width: impl Into<Option<f32>>) -> Self {
        let mixed = compact && content.iter().any(|b| matches!(b, Block::Text(p) if !p.inline_code.is_empty()));
        Self { compact, mixed, width: width.into() }
    }
    fn gap(self) -> f32 {
        if self.mixed { 12. } else { 8. }
    }
}
pub fn message(source: &str, turn: &str, compact: bool, cx: &Cx) -> Div {
    let content = blocks(source);
    let look = Look::of(&content, compact, None);
    col().w_full().min_w_0().gap(px(look.gap())).children(
        content.into_iter().enumerate().map(|(i, b)| block(b, i, format!("{turn}-{i}"), look, &Default::default(), cx)),
    )
}
fn block(content: Block, i: usize, id: String, look: Look, inside: &rows::Heights, cx: &Cx) -> Div {
    tally("blocks", 1);
    let compact = look.compact;
    match content {
        Block::Text(p) => p.view(id, compact),
        Block::Code(code) => card(id, code, look.width.map(|width| (inside, width)), cx)
            .when(compact && !look.mixed, |d| d.mt(px(if i == 0 { 10. } else { 2. }))),
        Block::Rule => div().h(px(1.)).bg(rgb(HOVER)),
        Block::Row(cells, header) => {
            row().items_start().border_b_1().border_color(rgb(HOVER)).when(header, |d| d.bg(rgb(CARD))).children(
                cells
                    .into_iter()
                    .enumerate()
                    .map(|(j, p)| div().min_w_0().flex_1().px(px(6.)).child(p.view(format!("{id}-{j}"), compact))),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Block, InlineGlyph, blocks, px, rows, split};
    #[gpui::test]
    fn compact_code_draws_at_measured_width_with_both_insets(cx: &mut gpui::TestAppContext) {
        use gpui::{AvailableSpace, point, size};
        let cx = cx.add_empty_window();
        let source = "Use `peer` or `split`.\nNext line.";
        let Block::Text(text) = blocks(source).remove(0) else { panic!() };
        let style = text.runs[1].clone();
        let expected = cx
            .update(|window, _| window.text_system().shape_line("peer".into(), px(13.), &[style], None).width)
            + px(12.);
        for width in [360., 320., 50.] {
            let Block::Text(text) = blocks(source).remove(0) else { panic!() };
            let (glyphs, parts) = cx.draw(
                point(px(0.), px(0.)),
                size(AvailableSpace::Definite(px(width)), AvailableSpace::MaxContent),
                |_, _| super::InlineParagraph { text, id: "test".into() },
            );
            let measured = glyphs.iter().filter(|g| g.run == 1).fold(px(0.), |sum, g| sum + g.width);
            assert!((measured - expected).abs() < px(0.01));
            assert!(parts.len() >= 5);
            assert!(rows(&glyphs, px(width)).len() >= 2);
        }
    }

    #[test]
    fn closing_punctuation_stays_with_the_code_before_it_when_a_row_breaks_there() {
        let glyph = |bytes: std::ops::Range<usize>, width: f32, closing: bool| InlineGlyph {
            bytes,
            run: 0,
            width: px(width),
            break_after: false,
            space: false,
            newline: false,
            closing,
        };
        // "abc" fills a 30 px row; ")" and "." would start the next one alone
        let glyphs = vec![
            glyph(0..1, 10., false),
            glyph(1..2, 10., false),
            glyph(2..3, 10., false),
            glyph(3..4, 5., true),
            glyph(4..5, 5., true),
        ];
        assert_eq!(rows(&glyphs, px(30.)), [0..2, 2..5]);
        // text without closing punctuation breaks where it did
        let glyphs =
            vec![glyph(0..1, 10., false), glyph(1..2, 10., false), glyph(2..3, 10., false), glyph(3..4, 10., false)];
        assert_eq!(rows(&glyphs, px(30.)), [0..3, 3..4]);
    }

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

    #[test]
    fn mixed_paragraph_ranges_keep_code_and_links_separate() {
        let data = blocks("Use `peer` and [`split`](https://example.org).");
        let Block::Text(p) = &data[0] else { panic!() };
        assert_eq!(p.body, "Use peer and split.");
        assert_eq!(p.inline_code, [1, 3]);
        assert_eq!(&p.body[p.links[0].0.clone()], "split");
    }

    #[test]
    fn inline_wrapping_prefers_spaces_then_breaks_long_words() {
        let chars = "ab cdef\nx";
        let glyphs = chars
            .char_indices()
            .map(|(i, c)| InlineGlyph {
                bytes: i..i + 1,
                run: 0,
                width: px(5.),
                break_after: c == ' ',
                space: c == ' ',
                newline: c == '\n',
                closing: false,
            })
            .collect::<Vec<_>>();
        assert_eq!(rows(&glyphs, px(15.)), [0..3, 3..6, 6..7, 8..9]);
        assert_eq!(rows(&glyphs, px(35.)), [0..7, 8..9]);
        assert_eq!(rows(&glyphs, px(0.)).last(), Some(&(8..9)));
    }
    #[test]
    fn only_http_links_are_active_and_html_remains_literal() {
        let data = blocks(
            "**Test** [ok](https://example.org) [no](file:///tmp/a) ![label](https://example.org/image) <b>literal</b>",
        );
        let Block::Text(p) = &data[0] else { panic!() };
        assert_eq!(p.links.len(), 1);
        assert_eq!(&p.body[p.links[0].0.clone()], "ok");
        assert_eq!(p.body, "Test ok no label <b>literal</b>");
        assert_eq!(p.runs.iter().map(|r| r.len).sum::<usize>(), p.body.len());
    }
    #[test]
    fn code_is_kept_verbatim_and_tables_remain_structured() {
        let data = blocks("~~~diff example\n-a\n+b\n~~~\n\n|A|B|\n|---|---|\n|1|2|");
        assert!(matches!(&data[0],Block::Code(c) if c.lang=="diff"&&c.raw=="-a\n+b"));
        assert!(matches!(&data[1],Block::Row(row,true) if row.len()==2));
        assert!(matches!(&data[2],Block::Row(row,false) if row[0].body=="1"));
    }
    #[test]
    fn leading_thoughts_never_leak_into_the_answer() {
        assert_eq!(split("", "  <think> x"), ("x", "", false));
        assert_eq!(split("", "<think> x </think>\nY"), ("x", "Y", true));
        assert_eq!(split("explicit", ""), ("explicit", "", false));
    }
    #[test]
    fn streaming_reuses_complete_blocks_but_keeps_code_and_lists_together() {
        let mut parsed = super::Parsed::default();
        let first = "**Ready** to go.\n\n";
        parsed.update(&format!("{first}~~~rust\nlet x = 1;\n\n"), true);
        assert_eq!(parsed.settled, (first.len(), 1));
        let Block::Text(p) = &parsed.content[0] else { panic!() };
        let storage = p.body.as_ptr();
        let code = format!("{first}~~~rust\nlet x = 1;\n\nlet y = 2;\n~~~\n\n");
        parsed.update(&format!("{code}1. one\n\n2. two"), true);
        assert_eq!(parsed.settled, (code.len(), 2));
        let Block::Text(p) = &parsed.content[0] else { panic!() };
        assert_eq!(p.body.as_ptr(), storage);
        assert!(matches!(&parsed.content[1],Block::Code(c) if c.raw=="let x = 1;\n\nlet y = 2;"));
        assert!(matches!(&parsed.content[3],Block::Text(p) if p.body.starts_with("2.")));
        parsed.update("A new **answer**", true);
        assert_eq!(parsed.content.len(), 1);
        assert!(matches!(&parsed.content[0],Block::Text(p) if p.body=="A new answer"));
    }

    #[test]
    fn finishing_markdown_resolves_references_in_earlier_paragraphs() {
        let mut parsed = super::Parsed::default();
        let first = "A [link][ref] and a 🚲.\n\n";
        parsed.update(first, true);
        assert_eq!(parsed.settled, (first.len(), 1));
        let source = format!("{first}[ref]: https://example.org\n");
        parsed.update(&source, true);
        parsed.update(&source, false);
        assert!(matches!(&parsed.content[0], Block::Text(p) if p.links.len()==1 && p.body=="A link and a 🚲."));
    }
}

use std::time::{Duration, Instant};
use std::{io, ops};

use grep::matcher::Matcher;
use grep::regex::RegexMatcherBuilder;
use grep::searcher::{BinaryDetection, Searcher, SearcherBuilder, SinkError, SinkMatch};

use regex_cursor::Input;
use regex_cursor::engines::meta::Regex;
use zi_text::{AnyText, RopeCursor, Text};

use super::state::State;
use super::{Active, search, set_error};
use crate::{BufferId, Editor, Mode, VerticalAlignment};

pub(super) fn scan_buffer(text: &dyn AnyText, regex: &Regex) -> Box<[Match]> {
    let input = Input::new(RopeCursor::new(text.byte_slice(..)));
    let start = Instant::now();
    regex
        .find_iter(input)
        // Search runs on the editor thread, so cap the work even if we miss some matches.
        .take(1000)
        .take_while(|_| start.elapsed() < Duration::from_millis(20))
        .map(|m| {
            let byte_range = m.range().clone();
            #[cfg(debug_assertions)]
            text.byte_slice(byte_range.clone());
            Match { byte_range }
        })
        .collect()
}

const NUL: u8 = 0;

#[derive(Default)]
pub(super) struct SearchState {
    last_update: Option<(BufferId, String)>,
    /// Whether to highlight search matches
    pub(super) hlsearch: bool,
    matches: Vec<Match>,
    match_idx: usize,
}

impl SearchState {
    /// Prepare to update the search state for a new query, if no change is needed, return false.
    /// Otherwise, return true and update the state. The caller must then call `set_matches`.
    pub(super) fn prepare_update(&mut self, buffer_id: BufferId, query: &str) -> bool {
        let changed = self.last_update.as_ref().is_none_or(|(last_buffer_id, last_query)| {
            buffer_id != *last_buffer_id || query != *last_query
        });
        if changed {
            self.last_update = Some((buffer_id, query.to_string()));
        }
        changed
    }

    pub(super) fn matches(&self) -> &[Match] {
        &self.matches
    }

    pub(super) fn set_matches(&mut self, start_byte: usize, matches: impl Into<Vec<Match>>) {
        self.matches = matches.into();
        self.match_idx =
            self.matches.iter().position(|m| m.byte_range.start >= start_byte).unwrap_or(0);
    }

    pub(super) fn current_match_idx(&self) -> usize {
        self.match_idx
    }

    pub(super) fn current_match(&self) -> Option<&Match> {
        self.matches.get(self.match_idx)
    }

    pub(super) fn next_match(&mut self) -> Option<&Match> {
        if self.matches.is_empty() {
            return None;
        }

        self.match_idx = (self.match_idx + 1) % self.matches.len();
        self.matches.get(self.match_idx)
    }

    pub(super) fn prev_match(&mut self) -> Option<&Match> {
        if self.match_idx == 0 {
            self.match_idx = self.matches.len() - 1;
        } else {
            self.match_idx -= 1;
        }

        self.matches.get(self.match_idx)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub(crate) byte_range: ops::Range<usize>,
}

impl Match {
    #[inline]
    pub fn range(&self) -> ops::Range<usize> {
        self.byte_range.clone()
    }
}

pub(super) fn matcher(query: &str) -> impl Matcher + Clone {
    let mut builder = RegexMatcherBuilder::new();
    builder.case_smart(true).ban_byte(Some(NUL)).whole_line(false);
    match builder.build(query) {
        Ok(matcher) => matcher,
        // if the regex is invalid, just treat the query as literal instead of a regex
        Err(_err) => builder
            .fixed_strings(true)
            .build(query)
            .expect("don't think it can fail with fixed strings"),
    }
}

pub(super) fn searcher() -> Searcher {
    SearcherBuilder::new()
        // maybe there's stronger heuristic, but a null byte is probably a decent indicator
        .binary_detection(BinaryDetection::quit(NUL))
        .line_number(true)
        .build()
}

#[derive(Clone, Debug)]
pub(crate) struct Sink<F>(pub F)
where
    F: FnMut(u64, &str, ops::Range<usize>) -> io::Result<bool>;

impl<F> grep::searcher::Sink for Sink<F>
where
    F: FnMut(u64, &str, ops::Range<usize>) -> Result<bool, io::Error>,
{
    type Error = io::Error;

    fn matched(&mut self, _searcher: &Searcher, mat: &SinkMatch<'_>) -> Result<bool, io::Error> {
        let matched = match std::str::from_utf8(mat.bytes()) {
            Ok(matched) => matched,
            Err(err) => return Err(io::Error::error_message(err)),
        };

        let Some(line_number) = mat.line_number() else {
            let msg = "line numbers not enabled";
            return Err(io::Error::error_message(msg));
        };

        let start_byte = mat.absolute_byte_offset() as usize;
        let mut byte_range = start_byte..start_byte + matched.len();
        if matched.ends_with('\n') {
            byte_range.end -= 1;
        }

        (self.0)(line_number, matched, byte_range)
    }
}

impl Editor {
    pub(super) fn update_search(&mut self) {
        let view = self.tree().active();
        let active_buffer = self.view(view).buffer();

        let State::Command(state) = &mut self.state else { return };

        let (k, query) = state.buffer().split_at(1);
        match k {
            ":" => {}
            "/" => {
                use regex_cursor::engines::meta::Regex;

                if query.is_empty() {
                    return;
                }

                if !self.search_state.prepare_update(active_buffer, query) {
                    return;
                }

                let regex = match Regex::new(query) {
                    Ok(regex) => regex,
                    Err(err) => return set_error!(self, err),
                };

                let (view, buf) = self.db.view_and_buffer_mut(self.tree.active());

                let text = buf.text();
                self.search_state.set_matches(
                    text.point_to_byte(view.cursor()),
                    search::scan_buffer(text, &regex),
                );

                self.goto_match(|s| s.current_match());
            }
            _ => unreachable!(),
        }
    }

    pub fn search(&mut self, query: &str) -> impl Iterator<Item = &Match> {
        self.search_mode();
        let State::Command(state) = &mut self.state else { unreachable!("search_mode set state") };
        state.buffer.push_str(query);
        self.update_search();
        self.matches()
    }

    pub(crate) fn search_mode(&mut self) {
        self.set_mode(Mode::Command);
        let State::Command(state) = &mut self.state else { unreachable!() };
        state.buffer.clear();
        state.buffer.push('/');
    }

    fn goto_match(&mut self, f: impl FnOnce(&mut SearchState) -> Option<&Match>) -> Option<Match> {
        self.update_search();

        // reselect the current match if the search is not active
        let mat = if self.search_state.hlsearch {
            f(&mut self.search_state)
        } else {
            self.search_state.current_match()
        }?
        .clone();

        self.search_state.hlsearch = true;
        self.reveal(Active, mat.range().start, VerticalAlignment::Center);
        Some(mat)
    }

    pub fn goto_next_match(&mut self) -> Option<Match> {
        self.goto_match(search::SearchState::next_match)
    }

    pub fn goto_prev_match(&mut self) -> Option<Match> {
        self.goto_match(search::SearchState::prev_match)
    }

    // Bit odd for a method with this name to require a mutable reference.
    // Can consider using some interior mutability.
    pub fn matches(&mut self) -> impl ExactSizeIterator<Item = &Match> {
        self.update_search();
        self.search_state.matches().iter()
    }
}

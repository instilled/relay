//! `impl App` — what the keys, the mouse and a paste do on the list.

use super::app::{App, Arm, Mode, Search};
use super::draw::{hit_row, hit_tag};
use super::{help, line};
use crate::query;
use crate::rows::{self, Names};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

/// `^j` and `^k` are `↓` and `↑`, as in vi.
pub fn vi_step(k: KeyEvent) -> KeyEvent {
    if k.modifiers != KeyModifiers::CONTROL {
        return k;
    }
    match k.code {
        KeyCode::Char('j') => KeyEvent::from(KeyCode::Down),
        KeyCode::Char('k') => KeyEvent::from(KeyCode::Up),
        _ => k,
    }
}

/// A key that adds a line to the command line: `shift+enter`, `alt+enter`,
/// or `^j` (a line feed).
pub fn is_newline(k: &KeyEvent) -> bool {
    match k.code {
        KeyCode::Enter => k.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT),
        KeyCode::Char('j') => k.modifiers == KeyModifiers::CONTROL,
        _ => false,
    }
}

/// `⇧↑` and `⇧↓` move the line under the cursor: up is `true`.
pub fn reorder_step(k: &KeyEvent) -> Option<bool> {
    match (k.code, k.modifiers) {
        (KeyCode::Up, KeyModifiers::SHIFT) => Some(true),
        (KeyCode::Down, KeyModifiers::SHIFT) => Some(false),
        _ => None,
    }
}

impl App {
    pub fn key(&mut self, k: KeyEvent) {
        self.flash = None;
        // A key armed by its first press stays armed only until the very next
        // key: its own second press acts, anything else disarms it.
        let armed = self.arm.take();
        // Over a session `read` paused, `read` again goes straight back to it.
        if self.over.is_some() && self.config.keys.read.is(&k) {
            return self.over_done();
        }
        // The picker, the reader, then the to-dos, while open, have every key.
        if self.picker.is_some() {
            return self.picker_key(k);
        }
        if self.reader.is_some() {
            return self.reader_key(k, armed);
        }
        if self.todo_box.is_some() {
            return self.todo_key(k, armed);
        }
        // A name being typed has every key until it is done.
        match self.mode {
            Mode::Rename(_) => return self.key_rename(k),
            Mode::Ask(_) => return self.key_ask(k),
            Mode::Clean(_) => return self.key_clean(k),
            Mode::List => {}
        }
        // The filters are on ctrl keys, so every letter types: `^a` agents,
        // `^l` shells, `^o` hidden, whatever is being typed. Except `^a`
        // while a line has text: there it goes to the line's start, as a
        // shell's does.
        let typing = !self.cmd.is_empty() || self.search.as_ref().is_some_and(|s| !s.line.text().is_empty());
        if k.modifiers == KeyModifiers::CONTROL {
            match k.code {
                KeyCode::Char('a') if !typing => return self.toggle_agents(),
                KeyCode::Char('l') => return self.toggle_shells(),
                KeyCode::Char('o') => return self.toggle_hidden(),
                _ => {}
            }
        }
        if (k.code, k.modifiers) == (KeyCode::Char('f'), KeyModifiers::CONTROL) {
            match self.search.take() {
                Some(_) => {}
                None => self.open_search(),
            }
            return;
        }
        if self.search.is_some() {
            self.key_search(k, armed);
            return;
        }
        // The grid of keys takes `^h`, `F1` and, while it is up, `esc` first.
        match help::take(self.help, &k) {
            help::Take::Toggle => {
                self.help = !self.help;
                return;
            }
            help::Take::Close => {
                self.help = false;
                return;
            }
            help::Take::Pass => {}
        }
        // The command line, once it has text, has the keys it edits with;
        // the rest are the list's as ever.
        if !self.cmd.is_empty() {
            // While the `/` menu shows, `↑↓` and `^k^j` move its light.
            let step = match (k.code, k.modifiers) {
                (KeyCode::Down, KeyModifiers::NONE) | (KeyCode::Char('j'), KeyModifiers::CONTROL) => Some(true),
                (KeyCode::Up, KeyModifiers::NONE) | (KeyCode::Char('k'), KeyModifiers::CONTROL) => Some(false),
                _ => None,
            };
            if let Some(down) = step
                && self.menu_step(down)
            {
                return;
            }
            // `home` and `end` go to the line's ends while it has text.
            match k.code {
                KeyCode::Home | KeyCode::End => {
                    if k.code == KeyCode::Home {
                        self.cmd.line.home();
                    } else {
                        self.cmd.line.end();
                    }
                    return self.retyped();
                }
                // `shift+enter` adds a line, where the terminal tells it from
                // `enter` (the keyboard protocol `enter_screen` asks for);
                // `alt+enter` (`ESC CR`) and `^j` (a line feed: what iTerm2
                // or a terminal set up for Claude Code sends for
                // `shift+enter`, and what tmux passes on) do everywhere. Not
                // on a `/` line, which is one command: there `enter` and its
                // kin run it, and `^j` is `↓` as on an empty line.
                KeyCode::Enter | KeyCode::Char('j')
                    if is_newline(&k) && !super::slash::is_command(self.cmd.line.text()) =>
                {
                    self.cmd.line.insert("\n");
                    return self.retyped();
                }
                // `↑↓` walk a line of several, and past its first or last
                // line move on the list as ever.
                KeyCode::Up | KeyCode::Down
                    if k.modifiers.is_empty() && {
                        let rows = self.line_rows();
                        self.cmd.line.vertical(k.code == KeyCode::Up, &rows)
                    } =>
                {
                    return self.retyped();
                }
                _ => {}
            }
            match self.cmd.line.key(&k) {
                line::Act::Typing => return self.retyped(),
                line::Act::Submit => return self.run_line(),
                line::Act::Cancel => return self.cmd.clear(),
                line::Act::Complete => return self.complete_line(),
                line::Act::Nothing => {}
            }
        }
        // Any key that types starts the line: `/` a command, anything else
        // a session to start. Searching is `^f`'s.
        if self.cmd.is_empty()
            && let KeyCode::Char(c) = k.code
            && !c.is_whitespace()
            && !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            self.help = false;
            self.cmd.line.insert(&c.to_string());
            return self.retyped();
        }
        if (k.code, k.modifiers) == (KeyCode::Char('s'), KeyModifiers::CONTROL) {
            return self.toggle_grouping();
        }
        self.key_list(vi_step(k), armed);
    }

    /// `^f`: search, starting from the filter already in force.
    pub fn open_search(&mut self) {
        // What is typed now narrows the list: the keys would only be in
        // the way.
        self.help = false;
        let mut l = line::Line::default();
        l.set_with_cursor(self.filter.clone(), self.filter.len());
        self.search = Some(Search {
            line: l,
            before: self.filter.clone(),
        });
    }

    /// A key while searching: typing narrows at once and puts the cursor on
    /// the best match, `enter` keeps the search, `esc` puts back the filter
    /// from before, `tab` completes a token or else goes to the next match;
    /// the arrows still move through what is left.
    fn key_search(&mut self, k: KeyEvent, armed: Option<Arm>) {
        let Some(s) = self.search.as_mut() else {
            return;
        };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if k.code == KeyCode::Enter || (ctrl && k.code == KeyCode::Char('j')) {
            self.search = None;
            return;
        }
        if k.code == KeyCode::BackTab {
            self.next_match(true);
            return;
        }
        match s.line.key(&k) {
            line::Act::Typing => {
                let now = s.line.text().trim().to_string();
                if now != self.filter {
                    self.filter = now;
                    self.land();
                }
            }
            line::Act::Cancel => {
                if let Some(s) = self.search.take() {
                    self.filter = s.before;
                    self.settle();
                }
            }
            line::Act::Complete => self.complete_search(),
            line::Act::Submit => self.search = None,
            line::Act::Nothing => self.key_list(vi_step(k), armed),
        }
    }

    /// `tab` in a search: the token names, then a token's values — states,
    /// kinds, projects, branches, topics. One fits: taken. Several: what they share,
    /// and the rest shown in the footer. None — a plain word, or no word at
    /// all after one — and it goes to the next match instead.
    fn complete_search(&mut self) {
        let names = Names::new(&self.config.list.names);
        let mut projects: Vec<String> = self
            .lines_with("")
            .iter()
            .filter_map(|l| match l {
                rows::Line::Group(h) if h.is_project() => Some(h.name.clone()),
                _ => None,
            })
            .chain(names.paths().iter().map(|p| names.workspace(p)))
            .collect();
        projects.sort();
        projects.dedup();
        let branches: Vec<String> = self.checkouts.values().filter_map(|c| c.branch.clone()).collect();
        let kinds = rows::list_kinds();
        let topics: Vec<String> = self.prefs().topics.iter().map(|t| t.name.clone()).collect();
        let Some(s) = self.search.as_ref() else {
            return;
        };
        let (text, cur) = (s.line.text().to_string(), s.line.cursor());
        let start = text[..cur].rfind(' ').map_or(0, |i| i + 1);
        let word = &text[start..cur];
        let cands = query::complete(word, &projects, &branches, &kinds, &topics);
        if (cands.is_empty() || word.is_empty()) && self.next_match(false) {
            return;
        }
        let take = match cands.as_slice() {
            [] => return,
            [one] if one.ends_with(':') => one.clone(),
            [one] => format!("{one} "),
            many => {
                let mut prefix = many[0].clone();
                for c in &many[1..] {
                    while !c.starts_with(&prefix) {
                        prefix.pop();
                    }
                }
                if prefix.len() <= word.len() {
                    self.say(many.join(" · "));
                    return;
                }
                prefix
            }
        };
        let Some(s) = self.search.as_mut() else {
            return;
        };
        let line = format!("{}{take}{}", &text[..start], &text[cur..]);
        s.line.set_with_cursor(line, start + take.len());
        self.filter = s.line.text().trim().to_string();
        self.land();
    }

    /// What is not typed: moving about, backing out, and acting on the line
    /// under the cursor.
    fn key_list(&mut self, k: KeyEvent, armed: Option<Arm>) {
        let page = self.list_h.get().saturating_sub(2).max(1) as isize;
        if let Some(up) = reorder_step(&k) {
            return self.reorder(up);
        }
        if self.config.keys.read.is(&k) {
            return self.open_picker();
        }
        match (k.code, k.modifiers) {
            (KeyCode::Enter, _) => self.enter(),
            (KeyCode::Char('x'), KeyModifiers::CONTROL) => self.key_x(armed),
            (KeyCode::Char('r'), KeyModifiers::CONTROL) => self.rename_here("ctrl+r"),
            (KeyCode::Char('t'), KeyModifiers::CONTROL) => self.toggle_pin("ctrl+t"),
            (KeyCode::Char('g'), KeyModifiers::CONTROL) => self.open_last_reply(),
            (KeyCode::Char('n'), KeyModifiers::CONTROL) => self.next_needing(),
            (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
                if armed == Some(Arm::Quit) {
                    self.quit = true;
                } else {
                    self.arm = Some(Arm::Quit);
                    self.say("press ctrl+c again to quit");
                }
            }
            (KeyCode::Char(' '), m) if !m.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => self.toggle_peek(),
            // The peek pane closes first, as the grid does.
            (KeyCode::Esc, _) if self.peek.is_some() => self.peek = None,
            (KeyCode::Esc, _) => {
                if !self.filter.is_empty() {
                    self.filter.clear();
                    self.settle();
                }
            }
            (KeyCode::Down, _) => self.step(1),
            (KeyCode::Up, _) => self.step(-1),
            (KeyCode::Home, _) => self.step(isize::MIN),
            (KeyCode::End, _) => self.step(isize::MAX),
            (KeyCode::PageDown, _) if self.scroll_peek(false) => {}
            (KeyCode::PageUp, _) if self.scroll_peek(true) => {}
            (KeyCode::PageDown, _) => self.step(page),
            (KeyCode::PageUp, _) => self.step(-page),
            _ => {}
        }
    }

    /// The wheel steps the cursor a line a tick — the list scrolls to follow
    /// it — and a click puts it on the line clicked. A pointer that only
    /// moves leaves it be: the wheel's cursor is never pulled back to
    /// wherever the pointer rests. All only over the list itself.
    pub fn mouse(&mut self, m: MouseEvent) {
        if self.picker.is_some() {
            return self.picker_mouse(m);
        }
        if self.reader.is_some() {
            return self.reader_mouse(m);
        }
        if self.todo_box.is_some() {
            return self.todo_mouse(m);
        }
        if !self.hit.borrow().has(m.column, m.row) {
            return;
        }
        match m.kind {
            MouseEventKind::ScrollDown => self.step(1),
            MouseEventKind::ScrollUp => self.step(-1),
            MouseEventKind::Down(MouseButton::Left) => {
                // A row's tag opens what it says.
                let tag = hit_tag(&self.hit.borrow(), m.column, m.row);
                if let Some(key) = tag {
                    return self.open_tag(&key);
                }
                // Bound first: the borrow has to be done with before `select`.
                let key = hit_row(&self.hit.borrow(), m.column, m.row);
                if key.is_some() {
                    self.select(key);
                }
            }
            _ => {}
        }
    }

    /// `tab` on the command line: the word under the cursor completed. Not
    /// in a reply, which is words for a session: only a command typed there.
    fn complete_line(&mut self) {
        if let Some(r) = self.reply_to()
            && self.reply_line(r) != super::peek::ReplyLine::Command
        {
            return;
        }
        // A command lit by `↑↓`, or one the name only matches inside: `tab`
        // takes the one lit.
        let text = self.cmd.line.text();
        let (word, _) = super::slash::split(text);
        let starts = |c: &super::slash::Cmd| c.name.starts_with(word) || c.alias.is_some_and(|a| a.starts_with(word));
        // Those whose name it starts come first: where the first is not
        // one, none is.
        let inside = super::slash::menu(text).is_some_and(|m| m.first().is_some_and(|c| !starts(c)));
        if (self.cmd.pick.is_some() || inside) && self.take_lit() {
            return;
        }
        let (folder, name) = (self.line_folder(), self.name_here());
        let cmds = super::app::commands_of(&self.commands, &self.scanning);
        self.cmd.complete(&super::cmdline::Ctx {
            folder: &folder,
            reg: crate::rows::registry(),
            cmds,
            name: name.as_deref(),
            topics: &self.config.list.topics,
            default: &self.config.list.default,
        });
    }

    /// A paste goes into the search or a name being typed, as one line;
    /// elsewhere into the command line, its newlines kept (`\r\n` and `\r`
    /// as `\n`): a prompt or a script of several lines, which `enter` starts.
    pub fn paste(&mut self, s: &str) {
        if let Some(p) = self.picker.as_mut() {
            p.line.insert(&s.replace(['\r', '\n'], " "));
            p.at = 0;
            return;
        }
        if self.reader.is_some() {
            let s = s.replace("\r\n", "\n").replace('\r', "\n");
            self.reader_paste(&s);
            return;
        }
        if self.todo_box.is_some() {
            return self.todo_paste(s);
        }
        let to_line = matches!(self.mode, Mode::List) && self.search.is_none();
        let s: String = s
            .replace("\r\n", "\n")
            .chars()
            .map(|c| match c {
                '\n' | '\r' if to_line => '\n',
                '\n' | '\r' | '\t' => ' ',
                c => c,
            })
            .filter(|c| *c == '\n' || !c.is_control())
            .collect();
        // A name being typed takes it first.
        match &mut self.mode {
            Mode::Rename(r) => return r.line.insert(&s),
            // A choice is a key, never a paste.
            Mode::Ask(_) | Mode::Clean(_) => return,
            Mode::List => {}
        }
        let Some(search) = self.search.as_mut() else {
            self.cmd.line.insert(&s);
            return self.retyped();
        };
        search.line.insert(&s);
        let now = search.line.text().trim().to_string();
        if now != self.filter {
            self.filter = now;
            self.land();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_j_and_k_move() {
        let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
        assert_eq!(vi_step(ctrl('j')).code, KeyCode::Down);
        assert_eq!(vi_step(ctrl('k')).code, KeyCode::Up);
        // Plain j and k are letters, and other ctrl keys are left alone.
        let j = KeyEvent::from(KeyCode::Char('j'));
        assert_eq!(vi_step(j), j);
        assert_eq!(vi_step(ctrl('x')), ctrl('x'));
    }
}

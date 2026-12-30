//! The WinUI 3 window. Disk and network work happens in the background.

use crate::card::{self, CardState};
use crate::locales::{self, APP_NAME, t};
use crate::notices::{self, Block, Document};
use crate::record::RecordPage;
use crate::search;
use crate::{setup, win};
use std::collections::{HashSet, VecDeque};
use std::time::{Duration, SystemTime};
use tldwarden_core::{
    self as core, Data, Domain, FullRecord, Language, RecordSource, SortOrder, Theme,
};
use windows_reactor::*;

const MAX_PARALLEL: usize = 3;
const POLL: Duration = Duration::from_secs(3);
const DEFAULT_WIDTH: f64 = 900.0;
const MIN_WIDTH: f64 = 700.0;
const ESCAPE: u32 = 0x1B;
const ENTER: u32 = 0x0D;
const KEY_F: u32 = 0x46;
/// The search-or-add box is never wider than this.
const BOX_WIDTH: f64 = 640.0;
/// The only name in the code outside the language files.
const DEVELOPER: &str = "Bar\u{131}\u{15f} \u{d6}zy\u{fc}rek";
const REPOSITORY: &str = "github.com/barisozyurek/tldwarden";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Width of the list of settings groups.
const NAV_WIDTH: f64 = 232.0;
/// Label column of the formatted record; the longest registrar labels fit on one line.
const LABEL_WIDTH: f64 = 264.0;
/// Time for a new card to be laid out before the list scrolls to it.
const LAYOUT_DELAY: Duration = Duration::from_millis(150);

/// Segoe Fluent Icons glyphs.
pub mod glyph {
    pub const REFRESH: &str = "\u{E72C}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const ADD: &str = "\u{E710}";
    pub const SEARCH: &str = "\u{E721}";
    pub const CLEAR: &str = "\u{E894}";
    pub const SORT: &str = "\u{E8CB}";
    pub const BACK: &str = "\u{E72B}";
    pub const DOCUMENT: &str = "\u{E8A5}";
    pub const DELETE: &str = "\u{E74D}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const MORE: &str = "\u{E712}";
    pub const FORMATTED: &str = "\u{E8FD}";
    pub const RAW: &str = "\u{E943}";
    pub const CHECK: &str = "\u{E73E}";
    pub const GENERAL: &str = "\u{E713}";
    pub const APPEARANCE: &str = "\u{E790}";
    pub const CHECKS: &str = "\u{EA8F}";
    pub const ABOUT: &str = "\u{E946}";
}

pub fn run() -> Result<(), String> {
    App::run_component::<Window>(()).map_err(|e| format!("{e:?}"))
}

/// Stamp and contents of the data file; the stamp is taken before reading.
type Snapshot = (Option<SystemTime>, Result<Data, String>);

fn snapshot() -> Snapshot {
    let stamp = core::data_stamp();
    (stamp, core::load())
}

#[derive(Clone, Copy)]
pub enum Change {
    Background(bool),
    Startup(bool),
    CloseToTray(bool),
    Reminders(bool),
    Language(Language),
    Sort(SortOrder),
    CheckHours(u32),
    Theme(Theme),
}

/// A group of settings, one page each.
#[derive(Clone, Copy, PartialEq)]
pub enum Group {
    General,
    Appearance,
    Checks,
    About,
}

#[derive(Clone)]
pub enum Message {
    Loaded(Snapshot),
    Poll,
    IconSet,
    Input(String),
    Add,
    Added(String, Result<bool, String>, Snapshot),
    Settings(bool),
    ShowGroup(Group),
    PickSort(SortOrder),
    OpenLink(&'static str),
    /// GitHub's answer to which version is the latest.
    ReleaseChecked(Result<String, String>),
    OpenRelease,
    OpenDocument(Document),
    CloseDocument,
    /// Draws again, to restore a control the user cleared.
    Rerender,
    Refresh(String),
    RefreshAll,
    Refreshed(String, Result<(), String>, Snapshot),
    AskRemove(Option<String>),
    Remove(String),
    Written(Option<String>, Snapshot),
    Change(Change),
    Changed(Option<String>, Snapshot),
    AskUninstall(bool),
    Uninstall,
    Spawned(Option<String>),
    DismissError,
    Clear,
    FocusBox,
    Reveal,
    Width(f64),
    OpenRecord(String),
    CloseRecord,
    Source(RecordSource),
    View(bool),
    RecordLoaded(u64, Result<FullRecord, String>),
    Copy,
    Copied(bool),
}

/// This window's own question about the latest release.
#[derive(PartialEq)]
enum Check {
    NotAsked,
    Asking,
    Answered(String),
    Failed,
}

struct Window {
    check: Check,
    /// An opening window looks at most once whether to ask.
    looked_for_release: bool,
    /// The license page open over the About group.
    document: Option<Document>,
    data: Option<Data>,
    stamp: Option<SystemTime>,
    error: Option<String>,
    /// The text of the box that both searches the list and adds to it.
    input: String,
    input_error: Option<String>,
    settings_page: bool,
    group: Group,
    /// Grows with every choice in the sort flyout; a new button closes it.
    sort_round: u32,
    confirm: Option<String>,
    /// Names waiting for a lookup; `false` marks an automatic one that is rechecked first.
    queue: VecDeque<(String, bool)>,
    /// The overdue domains are refreshed once per window.
    refreshed_due: bool,
    running: HashSet<String>,
    saving: bool,
    icon_set: bool,
    confirm_uninstall: bool,
    record: Option<RecordPage>,
    width: f64,
    box_ref: ElementRef<TextBox>,
    /// The box takes the focus once, when the window opens.
    focused: bool,
    list_ref: ElementRef<ScrollView>,
    /// A newly added domain to scroll to.
    reveal: Option<String>,
    _reveal: Option<ComponentTimer>,
    requests: u64,
    /// The card height, scaled by the Windows text size.
    card_height: f64,
    _poll: ComponentTimer,
}

impl Window {
    /// The newer version to point out, if there is one.
    fn newer_version(&self) -> Option<&str> {
        let answer = match &self.check {
            Check::Answered(version) => Some(version.as_str()),
            _ => None,
        };
        let release = self.data.as_ref().and_then(|d| d.release.as_ref());
        core::newer_release(answer, release.map(|r| r.version.as_str()), VERSION)
    }

    fn ask_release(&mut self, context: &ComponentContext<Self>) {
        self.check = Check::Asking;
        let _ = context.spawn_background(|_| Message::ReleaseChecked(core::check_release()));
    }

    /// Once per window, and only if the remembered answer is a day old. A failure stays silent
    /// outside the About group.
    fn check_release_if_due(&mut self, context: &ComponentContext<Self>) {
        let Some(data) = &self.data else {
            return;
        };
        let checked = data.release.as_ref().map(|r| r.checked);
        if !std::mem::replace(&mut self.looked_for_release, true)
            && self.check == Check::NotAsked
            && core::check_due(checked, core::now())
        {
            self.ask_release(context);
        }
    }

    fn apply(&mut self, (stamp, data): Snapshot) {
        self.stamp = stamp;
        match data {
            Ok(data) => {
                core::set_language(data.settings.language);
                win::set_theme(data.settings.theme);
                self.data = Some(data);
            }
            // The old list stays on screen; it is never replaced by an empty one.
            Err(error) => self.error = Some(error),
        }
    }

    /// Opens the record page, or switches its source, and fetches off the UI thread.
    fn load_record(
        &mut self,
        name: String,
        source: RecordSource,
        context: &ComponentContext<Self>,
    ) {
        self.requests += 1;
        let request = self.requests;
        let raw_chosen = self.record.as_ref().is_some_and(|r| r.raw_chosen);
        self.record = Some(RecordPage {
            name: name.clone(),
            source,
            request,
            result: None,
            raw_chosen,
            copied: None,
        });
        let _ = context.spawn_background(move |_| {
            Message::RecordLoaded(request, core::full_record(&name, source))
        });
    }

    /// The name the box would add: valid and not in the list yet.
    fn new_name(&self) -> Option<String> {
        let data = self.data.as_ref()?;
        let name = core::normalize_domain(&self.input).ok()?;
        (!data.domains.iter().any(|d| d.name == name)).then_some(name)
    }

    /// The domains the box lets through, in the chosen order.
    fn matching(&self) -> Vec<Domain> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let mut domains = data.domains.clone();
        core::sort_domains(&mut domains, data.settings.sort);
        domains.retain(|d| search::domain_matches(&self.input, d));
        domains
    }

    fn scroll_to_new(&mut self) {
        let Some(name) = &self.reveal else {
            return;
        };
        if let Some(index) = self.matching().iter().position(|d| d.name == *name) {
            let offset = index as f64 * (self.card_height + 8.0);
            let _ = self.list_ref.request_scroll_to(0.0, offset, true, |_| {});
        }
        if !self.waiting(name) {
            self.reveal = None;
        }
    }

    fn waiting(&self, name: &str) -> bool {
        self.running.contains(name) || self.queue.iter().any(|(n, _)| n == name)
    }

    fn enqueue(&mut self, name: String, forced: bool, context: &ComponentContext<Self>) {
        if !self.waiting(&name) {
            self.queue.push_back((name, forced));
        }
        self.pump(context);
    }

    fn pump(&mut self, context: &ComponentContext<Self>) {
        while self.running.len() < MAX_PARALLEL {
            let Some((name, forced)) = self.queue.pop_front() else {
                break;
            };
            self.running.insert(name.clone());
            let _ = context.spawn_background(move |_| {
                // The tray process may have looked an overdue name up in the meantime.
                let due = forced
                    || core::load()
                        .is_ok_and(|data| core::due_domains(&data, core::now()).contains(&name));
                let result = if due { core::refresh(&name) } else { Ok(()) };
                Message::Refreshed(name, result, snapshot())
            });
        }
    }

    /// Once per window, brings the overdue domains up to date.
    fn refresh_due(&mut self, context: &ComponentContext<Self>) {
        let Some(data) = &self.data else {
            return;
        };
        if !std::mem::replace(&mut self.refreshed_due, true) {
            for name in core::due_domains(data, core::now()) {
                self.enqueue(name, false, context);
            }
        }
    }

    fn write(
        &self,
        context: &ComponentContext<Self>,
        change: impl FnOnce(&mut Data) + Send + 'static,
    ) {
        let _ = context.spawn_background(move |_| {
            let error = core::update(change).err();
            Message::Written(error, snapshot())
        });
    }
}

/// Saves a setting; the startup entry and the setting never diverge.
fn save_setting(change: Change) -> Option<String> {
    if let Change::Startup(on) = change
        && let Err(error) = setup::set_autostart(on)
    {
        return Some(error);
    }
    let saved = core::update(|data| {
        let settings = &mut data.settings;
        match change {
            Change::Background(on) => settings.background_checks = on,
            Change::Startup(on) => settings.start_with_windows = on,
            Change::CloseToTray(on) => settings.close_to_tray = on,
            Change::Reminders(on) => settings.reminders = on,
            Change::Language(language) => settings.language = language,
            Change::Sort(sort) => settings.sort = sort,
            Change::CheckHours(hours) => settings.check_hours = hours,
            Change::Theme(theme) => settings.theme = theme,
        }
    });
    match (saved, change) {
        (Err(error), Change::Startup(on)) => {
            let _ = setup::set_autostart(!on);
            Some(error)
        }
        (Err(error), _) => Some(error),
        (Ok(()), Change::Background(true)) => win::ensure_tray(),
        (Ok(()), _) => {
            win::reload_tray();
            None
        }
    }
}

/// Uninstall runs in its own process, which closes this window if needed.
fn spawn_setup(context: &ComponentContext<Window>, args: &'static [&'static str]) {
    let _ = context.spawn_background(move |_| {
        let result = std::env::current_exe()
            .and_then(|exe| std::process::Command::new(exe).args(args).spawn());
        Message::Spawned(
            result
                .err()
                .map(|e| (t().action_start_failed)(&e.to_string())),
        )
    });
}

impl Component for Window {
    type Input = ();
    type Message = Message;

    fn create(_: &(), context: &ComponentContext<Self>) -> Self {
        let _ = context.spawn_background(|_| {
            let snapshot = snapshot();
            if snapshot
                .1
                .as_ref()
                .is_ok_and(|d| d.settings.background_checks)
                && let Some(error) = win::ensure_tray()
            {
                return Message::Written(Some(error), snapshot);
            }
            Message::Loaded(snapshot)
        });
        Self {
            data: None,
            stamp: None,
            error: None,
            input: String::new(),
            input_error: None,
            settings_page: false,
            group: Group::General,
            check: Check::NotAsked,
            looked_for_release: false,
            document: None,
            sort_round: 0,
            confirm: None,
            queue: VecDeque::new(),
            refreshed_due: false,
            running: HashSet::new(),
            saving: false,
            icon_set: false,
            confirm_uninstall: false,
            record: None,
            width: DEFAULT_WIDTH,
            box_ref: ElementRef::new(),
            focused: false,
            list_ref: ElementRef::new(),
            reveal: None,
            _reveal: None,
            requests: 0,
            card_height: card::HEIGHT * win::text_scale(),
            _poll: context.set_timeout(POLL, Message::Poll),
        }
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        if !self.icon_set {
            // Dropped until the window is fully open, so retry on later messages until it succeeds.
            let _ = context.run_window(|window| {
                win::set_window_icon(window.as_raw());
                Message::IconSet
            });
        }
        match message {
            Message::Loaded(snapshot) => self.apply(snapshot),
            Message::IconSet => self.icon_set = true,
            Message::Poll => {
                self._poll = context.set_timeout(POLL, Message::Poll);
                if core::data_stamp() != self.stamp {
                    let _ = context.spawn_background(|_| Message::Loaded(snapshot()));
                }
            }
            Message::Input(text) => {
                if text != self.input {
                    self.input = text;
                    self.input_error = None;
                }
            }
            Message::Add => {
                let Some(name) = self.new_name() else {
                    // A listed name is already what the filter shows. Text that is neither a
                    // name nor a match gets the reason.
                    if !self.input.trim().is_empty()
                        && let Err(error) = core::normalize_domain(&self.input)
                        && self.matching().is_empty()
                    {
                        self.input_error = Some(error);
                    }
                    return;
                };
                self.input_error = None;
                let _ = context.spawn_background(move |_| {
                    let added = core::update(|data| {
                        if data.domains.iter().any(|d| d.name == name) {
                            return false;
                        }
                        data.domains.push(Domain {
                            name: name.clone(),
                            result: None,
                            last_success: None,
                            last_attempt: None,
                            last_error: None,
                            announced: None,
                        });
                        true
                    });
                    Message::Added(name, added, snapshot())
                });
            }
            Message::Added(name, added, snapshot) => {
                self.apply(snapshot);
                match added {
                    Ok(true) => {
                        self.input.clear();
                        self.reveal = Some(name.clone());
                        self._reveal = Some(context.set_timeout(LAYOUT_DELAY, Message::Reveal));
                        self.enqueue(name, true, context);
                    }
                    Ok(false) => {}
                    Err(error) => self.error = Some(error),
                }
            }
            Message::Reveal => self.scroll_to_new(),
            Message::ShowGroup(group) => {
                self.group = group;
                self.confirm_uninstall = false;
                if group == Group::About && matches!(self.check, Check::NotAsked | Check::Failed) {
                    self.ask_release(context);
                }
            }
            Message::ReleaseChecked(answer) => {
                self.check = answer.map_or(Check::Failed, Check::Answered);
            }
            Message::OpenRelease => {
                if let Some(version) = self.newer_version() {
                    win::open(&format!("https://{REPOSITORY}/releases/tag/v{version}"));
                }
            }
            Message::OpenDocument(document) => self.document = Some(document),
            Message::CloseDocument => self.document = None,
            Message::PickSort(order) => {
                self.sort_round += 1;
                let _ = context.sender().send(Message::Change(Change::Sort(order)));
            }
            Message::OpenLink(address) => win::open(&format!("https://{address}")),
            Message::Rerender => {}
            Message::Settings(open) => {
                if open {
                    self.group = Group::General;
                }
                self.settings_page = open;
                self.document = None;
                if open {
                    self.record = None;
                }
                self.confirm = None;
                self.confirm_uninstall = false;
            }
            Message::AskUninstall(ask) => self.confirm_uninstall = ask,
            Message::Uninstall => {
                self.confirm_uninstall = false;
                spawn_setup(context, &["--uninstall", "--confirmed"]);
            }
            Message::Spawned(error) => {
                if error.is_some() {
                    self.error = error;
                }
            }
            Message::Refresh(name) => self.enqueue(name, true, context),
            Message::RefreshAll => {
                let names: Vec<_> = self
                    .data
                    .iter()
                    .flat_map(|d| &d.domains)
                    .map(|d| d.name.clone())
                    .collect();
                for name in names {
                    self.enqueue(name, true, context);
                }
            }
            Message::Refreshed(name, result, snapshot) => {
                self.running.remove(&name);
                self.apply(snapshot);
                // A lookup error shows on its row; an error that could not be stored shows at the top.
                if let Err(error) = result
                    && self
                        .data
                        .iter()
                        .flat_map(|d| &d.domains)
                        .any(|d| d.name == name && d.last_error.is_none())
                {
                    self.error = Some(error);
                }
                // The lookup can move a new card in the sort order.
                if self.reveal.as_ref() == Some(&name) {
                    self._reveal = Some(context.set_timeout(LAYOUT_DELAY, Message::Reveal));
                }
                self.pump(context);
            }
            Message::AskRemove(name) => self.confirm = name,
            Message::Remove(name) => {
                self.confirm = None;
                self.queue.retain(|(n, _)| *n != name);
                self.write(context, move |data| data.domains.retain(|d| d.name != name));
            }
            Message::Written(error, snapshot) => {
                self.apply(snapshot);
                if error.is_some() {
                    self.error = error;
                }
            }
            Message::Change(change) => {
                let Some(data) = &self.data else {
                    return;
                };
                let s = &data.settings;
                let same = match change {
                    Change::Background(on) => on == s.background_checks,
                    Change::Startup(on) => on == s.start_with_windows,
                    Change::CloseToTray(on) => on == s.close_to_tray,
                    Change::Reminders(on) => on == s.reminders,
                    Change::Language(language) => language == s.language,
                    Change::Sort(sort) => sort == s.sort,
                    Change::CheckHours(hours) => hours == s.check_hours,
                    Change::Theme(theme) => theme == s.theme,
                };
                if same || self.saving {
                    return;
                }
                self.saving = true;
                let _ = context.spawn_background(move |_| {
                    let error = save_setting(change);
                    Message::Changed(error, snapshot())
                });
            }
            Message::Changed(error, snapshot) => {
                self.saving = false;
                self.apply(snapshot);
                if error.is_some() {
                    self.error = error;
                }
            }
            Message::DismissError => self.error = None,
            Message::Clear => {
                self.input.clear();
                self.input_error = None;
                let _ = self.box_ref.request_focus();
            }
            Message::FocusBox => {
                self.settings_page = false;
                self.document = None;
                self.record = None;
                let _ = self.box_ref.request_focus();
            }
            Message::Width(width) => self.width = width,
            Message::OpenRecord(name) => {
                self.confirm = None;
                let source = core::default_source(&name);
                self.load_record(name, source, context);
            }
            Message::CloseRecord => self.record = None,
            Message::Source(source) => {
                if let Some(page) = &self.record
                    && page.source != source
                {
                    self.load_record(page.name.clone(), source, context);
                }
            }
            Message::View(raw) => {
                if let Some(page) = &mut self.record {
                    page.raw_chosen = raw;
                    page.copied = None;
                }
            }
            Message::RecordLoaded(request, result) => {
                if let Some(page) = &mut self.record
                    && page.request == request
                {
                    page.result = Some(result);
                }
            }
            Message::Copy => {
                if let Some(text) = self.record.as_ref().and_then(RecordPage::shown_text) {
                    let _ = context.run_window(move |w| {
                        Message::Copied(win::set_clipboard(w.as_raw(), &text))
                    });
                }
            }
            Message::Copied(done) => {
                if let Some(page) = &mut self.record {
                    page.copied = Some(done);
                }
            }
        }
        self.refresh_due(context);
        self.check_release_if_due(context);
        if !self.focused && self.data.is_some() {
            self.focused = self.box_ref.request_focus();
        }
    }

    fn view(&self, _: &(), context: &mut ViewContext<Self>) -> View {
        context.window_title(win::window_title());
        context.on_window_size(context.callback(|size: WindowSize| Message::Width(size.width)));
        context.window_visuals(
            WindowVisuals::new()
                .backdrop(SystemBackdrop::Mica)
                .theme(win::window_theme(win::theme()))
                .client_size(DEFAULT_WIDTH, 720.0)
                .constraints(WindowConstraints {
                    min_width: Some(MIN_WIDTH),
                    min_height: Some(440.0),
                    ..Default::default()
                }),
        );
        let error: View = match &self.error {
            Some(error) => InfoBar::new()
                .margin(Thickness::new(20.0, 12.0, 20.0, 0.0))
                .severity(InfoBarSeverity::Error)
                .title(t().error_title)
                .message(error)
                .is_open(true)
                .on_closed(context.message(Message::DismissError))
                .into(),
            None => StackPanel::new().into(),
        };
        let page = if let Some(record) = &self.record {
            record_view(record, context)
        } else if let Some(document) = self.document {
            document_view(document, context)
        } else if self.settings_page {
            self.settings_view(context)
        } else {
            self.list_view(context)
        };
        let sender = context.sender();
        let shortcuts = RoutedCallback::new(move |key: KeyEventInfo| {
            let find = key.key.0 == KEY_F && key.modifiers == InputModifiers::CONTROL;
            if find {
                let _ = sender.send(Message::FocusBox);
            }
            find
        });
        Border::new()
            .on_preview_key_down(shortcuts)
            .content(
                Grid::new()
                    .rows([GridLength::Auto, GridLength::STAR])
                    .children((error, Border::new().grid_row(1).content(page))),
            )
            .into()
    }
}

/// Every text button, accent or standard, has the same box; only the fill differs.
pub fn button() -> Button {
    Button::new()
        .height(32.0)
        .vertical_alignment(VerticalAlignment::Center)
}

pub fn icon_button(glyph: &str, label: &str, column: i32, on_click: Callback<()>) -> View {
    Button::new()
        .grid_column(column)
        .automation_name(label)
        .style(ButtonStyle::Subtle)
        .width(32.0)
        .height(32.0)
        .padding(Thickness::new(0.0, 0.0, 0.0, 0.0))
        .vertical_alignment(VerticalAlignment::Center)
        .on_click(on_click)
        .content(FontIcon::new().glyph(glyph).font_size(16.0))
        .tooltip(label)
}

/// A small accent dot that says there is something new.
fn dot(shown: bool) -> Border {
    let size = if shown { 8.0 } else { 0.0 };
    Border::new()
        .width(size)
        .height(size)
        .corner_radius(4.0)
        .background(ThemeBrush::Accent)
}

/// The gear, with a dot at its top right while a newer release exists.
fn settings_button(newer: bool, on_click: Callback<()>) -> View {
    let label = if newer {
        t().settings_new
    } else {
        t().settings
    };
    Button::new()
        .grid_column(5)
        .automation_name(label)
        .style(ButtonStyle::Subtle)
        .width(32.0)
        .height(32.0)
        .padding(Thickness::new(0.0, 0.0, 0.0, 0.0))
        .vertical_alignment(VerticalAlignment::Center)
        .on_click(on_click)
        .content(
            Grid::new().width(28.0).height(28.0).children((
                FontIcon::new().glyph(glyph::SETTINGS).font_size(16.0),
                dot(newer)
                    .margin(Thickness::new(0.0, 3.0, 2.0, 0.0))
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .vertical_alignment(VerticalAlignment::Top),
            )),
        )
        .tooltip(label)
}

fn language_choice(language: Language, context: &mut ViewContext<Window>) -> View {
    const CHOICES: [Language; 3] = [Language::System, Language::English, Language::Turkish];
    let combo = ComboBox::new()
        .automation_name(t().language)
        .min_width(200.0)
        .items_source([
            t().language_system,
            locales::ENGLISH_NAME,
            locales::TURKISH_NAME,
        ])
        .selected_index(CHOICES.iter().position(|&c| c == language))
        .on_selection_changed(context.callback(|index: Option<usize>| {
            match index.and_then(|i| CHOICES.get(i)) {
                Some(&language) => Message::Change(Change::Language(language)),
                // Selection lost when the item texts change: render again to restore it.
                None => Message::Rerender,
            }
        }));
    // Keyed by language: replacing the items of a live ComboBox loses or changes its selection,
    // so a language change builds a new one.
    let key = format!("language-{:?}", core::locale());
    StackPanel::new()
        .keyed_children([keyed(key.as_str(), combo)])
        .into()
}

const SORT_ORDERS: [SortOrder; 4] = [
    SortOrder::RegisteredOldest,
    SortOrder::RegisteredNewest,
    SortOrder::ExpiryEarliest,
    SortOrder::ExpiryLatest,
];

fn sort_labels() -> [&'static str; 4] {
    [
        t().sort_registered_oldest,
        t().sort_registered_newest,
        t().sort_expiry_earliest,
        t().sort_expiry_latest,
    ]
}

/// The sort orders in a flyout under an icon button, the current one marked.
fn sort_button(sort: SortOrder, round: u32, context: &mut ViewContext<Window>) -> View {
    let rows: Vec<View> = sort_labels()
        .into_iter()
        .zip(SORT_ORDERS)
        .map(|(label, order)| {
            // The mark has its own column, so the four texts line up.
            let mark: View = if order == sort {
                FontIcon::new().glyph(glyph::CHECK).font_size(12.0).into()
            } else {
                StackPanel::new().into()
            };
            Button::new()
                .automation_name(label)
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Left)
                .on_click(context.message(Message::PickSort(order)))
                .content(
                    Grid::new()
                        .columns([GridLength::Pixel(24.0), GridLength::Auto])
                        .children((mark, TextBlock::new().grid_column(1).text(label))),
                )
                .into()
        })
        .collect();
    let list = StackPanel::new().spacing(2.0).children(rows);
    let current = SORT_ORDERS.iter().position(|&c| c == sort).unwrap_or(0);
    let tip = format!("{}: {}", t().sort_order, sort_labels()[current]);
    let button = Button::new()
        .automation_name(t().sort_order)
        .style(ButtonStyle::Subtle)
        .width(32.0)
        .height(32.0)
        .padding(Thickness::new(0.0, 0.0, 0.0, 0.0))
        .content(FontIcon::new().glyph(glyph::SORT).font_size(16.0))
        .tooltip(tip)
        .flyout_with(Flyout::rich(list).placement(FlyoutPlacement::BottomEdgeAlignedRight));
    let key = format!("sort-{round}");
    StackPanel::new()
        .keyed_children([keyed(key.as_str(), button)])
        .into()
}

fn theme_choice(theme: Theme, context: &mut ViewContext<Window>) -> View {
    const CHOICES: [Theme; 3] = [Theme::System, Theme::Dark, Theme::Light];
    let combo = ComboBox::new()
        .automation_name(t().theme)
        .min_width(200.0)
        .items_source([t().language_system, t().theme_dark, t().theme_light])
        .selected_index(CHOICES.iter().position(|&c| c == theme))
        .on_selection_changed(context.callback(|index: Option<usize>| {
            match index.and_then(|i| CHOICES.get(i)) {
                Some(&theme) => Message::Change(Change::Theme(theme)),
                None => Message::Rerender,
            }
        }));
    // Keyed by language for the same reason as the language list.
    let key = format!("theme-{:?}", core::locale());
    StackPanel::new()
        .keyed_children([keyed(key.as_str(), combo)])
        .into()
}

fn frequency_choice(hours: u32, enabled: bool, context: &mut ViewContext<Window>) -> View {
    let combo = ComboBox::new()
        .automation_name(t().check_frequency)
        .min_width(200.0)
        .is_enabled(enabled)
        .items_source(core::CHECK_HOURS.map(t().every_hours))
        .selected_index(core::CHECK_HOURS.iter().position(|&h| h == hours))
        .on_selection_changed(context.callback(|index: Option<usize>| {
            match index.and_then(|i| core::CHECK_HOURS.get(i)) {
                Some(&hours) => Message::Change(Change::CheckHours(hours)),
                None => Message::Rerender,
            }
        }));
    // Keyed by language for the same reason as the language list.
    let key = format!("frequency-{:?}", core::locale());
    StackPanel::new()
        .keyed_children([keyed(key.as_str(), combo)])
        .into()
}

fn text(content: impl AsRef<str>) -> TextBlock {
    TextBlock::new()
        .text(content)
        .text_wrapping(TextWrapping::Wrap)
}

/// Secondary text: keeps the theme color, only dimmed.
fn note(content: impl AsRef<str>) -> View {
    text(content).font_size(12.0).opacity(0.7).into()
}

fn critical(content: &str) -> View {
    Grid::new()
        .columns([GridLength::Auto, GridLength::STAR])
        .column_spacing(6.0)
        .children((
            FontIcon::new()
                .glyph(glyph::WARNING)
                .font_size(14.0)
                .foreground(ThemeBrush::SystemCritical),
            text(content)
                .grid_column(1)
                .font_weight(FontWeight::SEMI_BOLD)
                .foreground(ThemeBrush::SystemCritical),
        ))
        .into()
}

impl Window {
    /// One row: the search-or-add box with its button on the left, the list actions on the right.
    fn toolbar(&self, context: &mut ViewContext<Self>) -> View {
        // Page margins, the Add button and its gap, the gap between the groups, the right group.
        let others = 40.0 + 88.0 + 16.0 + 112.0;
        let box_width = (self.width - others).clamp(200.0, BOX_WIDTH);
        let sender = context.sender();
        let keys = RoutedCallback::new(move |key: KeyEventInfo| {
            let message = match key.key.0 {
                ENTER => Message::Add,
                ESCAPE => Message::Clear,
                _ => return false,
            };
            let _ = sender.send(message);
            true
        });
        let clear: View = if self.input.is_empty() {
            StackPanel::new().into()
        } else {
            Button::new()
                .automation_name(t().clear)
                .style(ButtonStyle::Subtle)
                .width(30.0)
                .height(28.0)
                .padding(Thickness::new(0.0, 0.0, 0.0, 0.0))
                .margin(Thickness::new(0.0, 0.0, 2.0, 0.0))
                .horizontal_alignment(HorizontalAlignment::Right)
                .vertical_alignment(VerticalAlignment::Center)
                .on_click(context.message(Message::Clear))
                .content(FontIcon::new().glyph(glyph::CLEAR).font_size(12.0))
                .tooltip(t().clear)
        };
        let search_box = Grid::new().width(box_width).children((
            Border::new().on_preview_key_down(keys).content(
                TextBox::new()
                    .element_ref(&self.box_ref)
                    .automation_name(t().box_name)
                    .placeholder_text(t().box_name)
                    .height(32.0)
                    .padding(Thickness::new(32.0, 5.0, 32.0, 6.0))
                    .text(&self.input)
                    .on_text_changed(
                        context.callback(|t: std::rc::Rc<str>| Message::Input(t.to_string())),
                    ),
            ),
            FontIcon::new()
                .glyph(glyph::SEARCH)
                .font_size(14.0)
                .opacity(0.7)
                .is_hit_test_visible(false)
                .margin(Thickness::new(10.0, 0.0, 0.0, 0.0))
                .horizontal_alignment(HorizontalAlignment::Left)
                .vertical_alignment(VerticalAlignment::Center),
            clear,
        ));
        let add = button()
            .grid_column(1)
            .automation_name(t().add)
            .margin(Thickness::new(8.0, 0.0, 0.0, 0.0))
            .style(ButtonStyle::Accent)
            .is_enabled(self.new_name().is_some())
            .on_click(context.message(Message::Add))
            .content(
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        FontIcon::new().glyph(glyph::ADD).font_size(12.0),
                        TextBlock::new().text(t().add),
                    )),
            );
        let sort: View = match &self.data {
            Some(data) => sort_button(data.settings.sort, self.sort_round, context),
            None => StackPanel::new().into(),
        };
        let busy = !self.running.is_empty() || !self.queue.is_empty();
        let empty = self.data.as_ref().is_none_or(|d| d.domains.is_empty());
        let refresh_all = Button::new()
            .grid_column(4)
            .automation_name(t().refresh_all)
            .style(ButtonStyle::Subtle)
            .width(32.0)
            .height(32.0)
            .padding(Thickness::new(0.0, 0.0, 0.0, 0.0))
            .margin(Thickness::new(8.0, 0.0, 8.0, 0.0))
            .is_enabled(!busy && !empty)
            .on_click(context.message(Message::RefreshAll))
            .content(FontIcon::new().glyph(glyph::REFRESH).font_size(16.0))
            .tooltip(t().refresh_all_tooltip);
        Grid::new()
            .margin(Thickness::new(20.0, 12.0, 20.0, 0.0))
            .columns([
                GridLength::Auto,
                GridLength::Auto,
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .children((
                search_box,
                add,
                Border::new().grid_column(3).content(sort),
                refresh_all,
                settings_button(
                    self.newer_version().is_some(),
                    context.message(Message::Settings(true)),
                ),
            ))
            .into()
    }

    fn list_view(&self, context: &mut ViewContext<Self>) -> View {
        // A thin line under the toolbar; the toolbar itself never moves.
        let input_error: View = self
            .input_error
            .as_deref()
            .map_or_else(|| StackPanel::new().into(), critical);
        Grid::new()
            .rows([GridLength::Auto, GridLength::Auto, GridLength::STAR])
            .children((
                self.toolbar(context),
                Border::new()
                    .grid_row(1)
                    .min_height(20.0)
                    .margin(Thickness::new(20.0, 2.0, 20.0, 2.0))
                    .content(input_error),
                ScrollView::new()
                    .element_ref(&self.list_ref)
                    .grid_row(2)
                    .content(self.domain_list(context)),
            ))
            .into()
    }

    fn domain_list(&self, context: &mut ViewContext<Self>) -> View {
        let panel = StackPanel::new()
            .margin(Thickness::new(20.0, 0.0, 20.0, 20.0))
            .spacing(8.0);
        let Some(data) = &self.data else {
            let message = if self.error.is_some() {
                t().list_unreadable
            } else {
                t().loading
            };
            return panel.children((note(message),)).into();
        };
        if data.domains.is_empty() {
            return panel
                .children((text(t().empty_hint)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .margin(Thickness::new(0.0, 48.0, 0.0, 0.0))
                    .opacity(0.7),))
                .into();
        }
        let domains = self.matching();
        if domains.is_empty() {
            let add: View = match self.new_name() {
                Some(name) => button()
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .on_click(context.message(Message::Add))
                    .content((t().add_name)(&core::display_domain(&name)))
                    .into(),
                None => StackPanel::new().into(),
            };
            return panel
                .children((
                    text(t().no_match).horizontal_alignment(HorizontalAlignment::Center),
                    add,
                ))
                .into();
        }
        let cards: Vec<_> = domains
            .into_iter()
            .map(|d| {
                keyed(
                    d.name.as_str(),
                    card::card(
                        &d,
                        CardState {
                            busy: self.waiting(&d.name),
                            confirm_remove: self.confirm.as_ref() == Some(&d.name),
                            height: self.card_height,
                        },
                        context,
                    ),
                )
            })
            .collect();
        panel.keyed_children(cards).into()
    }

    /// Like Windows Settings: the groups on the left, the chosen group's cards on the right.
    fn settings_view(&self, context: &mut ViewContext<Self>) -> View {
        let header = Grid::new()
            .columns([GridLength::Auto, GridLength::STAR])
            .column_spacing(8.0)
            .margin(Thickness::new(20.0, 12.0, 20.0, 0.0))
            .children((
                icon_button(
                    glyph::BACK,
                    t().back_to_list,
                    0,
                    context.message(Message::Settings(false)),
                ),
                text(t().settings)
                    .grid_column(1)
                    .font_size(18.0)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .vertical_alignment(VerticalAlignment::Center)
                    .automation_heading_level(AutomationHeadingLevel::Level2),
            ));
        let groups = [
            (Group::General, glyph::GENERAL, t().group_general),
            (Group::Appearance, glyph::APPEARANCE, t().group_appearance),
            (Group::Checks, glyph::CHECKS, t().group_checks),
            (Group::About, glyph::ABOUT, t().group_about),
        ];
        let newer = self.newer_version().is_some();
        let items: Vec<View> = groups
            .into_iter()
            .map(|(group, icon, label)| nav_item(group, icon, label, self.group, newer, context))
            .collect();
        let title = groups
            .iter()
            .find(|g| g.0 == self.group)
            .map_or("", |g| g.2);
        let cards: View = match &self.data {
            Some(data) => self.group_cards(&data.settings, context),
            None => note(t().settings_unreadable),
        };
        let page = StackPanel::new()
            .margin(Thickness::new(0.0, 0.0, 20.0, 20.0))
            .spacing(8.0)
            .children((
                text(title)
                    .font_size(20.0)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .margin(Thickness::new(0.0, 0.0, 0.0, 4.0))
                    .automation_heading_level(AutomationHeadingLevel::Level3),
                cards,
            ));
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .row_spacing(12.0)
            .children((
                header,
                Grid::new()
                    .grid_row(1)
                    .columns([GridLength::Pixel(NAV_WIDTH), GridLength::STAR])
                    .column_spacing(16.0)
                    .children((
                        StackPanel::new()
                            .margin(Thickness::new(16.0, 0.0, 0.0, 0.0))
                            .spacing(4.0)
                            .children(items),
                        // A scroll position belongs to its group.
                        Border::new()
                            .grid_column(1)
                            .content(keyed_scroller(self.group, page.into())),
                    )),
            ))
            .into()
    }

    fn group_cards(&self, s: &core::Settings, context: &mut ViewContext<Self>) -> View {
        let switch = |label: &str, on: bool, change: fn(bool) -> Change| -> View {
            ToggleSwitch::new()
                .automation_name(label)
                .on_content(t().on)
                .off_content(t().off)
                .is_on(on)
                .on_toggled(context.callback(move |value| Message::Change(change(value))))
                .into()
        };
        let cards: Vec<View> = match self.group {
            Group::General => {
                let startup = switch(
                    t().start_with_windows,
                    s.start_with_windows,
                    Change::Startup,
                );
                let tray = switch(t().close_to_tray, s.close_to_tray, Change::CloseToTray);
                let explains = if s.background_checks && !s.close_to_tray {
                    t().checks_stop_on_close
                } else {
                    t().tray_description
                };
                vec![
                    setting(t().start_with_windows, t().start_description, startup),
                    setting(t().close_to_tray, explains, tray),
                ]
            }
            Group::Appearance => vec![
                setting(
                    t().theme,
                    t().theme_description,
                    theme_choice(s.theme, context),
                ),
                setting(
                    t().language,
                    t().language_description,
                    language_choice(s.language, context),
                ),
            ],
            Group::Checks => {
                let background = switch(
                    t().background_checks,
                    s.background_checks,
                    Change::Background,
                );
                // Reminders come from the background process.
                let reminders = ToggleSwitch::new()
                    .automation_name(t().reminders)
                    .on_content(t().on)
                    .off_content(t().off)
                    .is_on(s.reminders)
                    .is_enabled(s.background_checks)
                    .on_toggled(context.callback(|on| Message::Change(Change::Reminders(on))))
                    .into();
                vec![
                    setting(
                        t().background_checks,
                        t().background_description,
                        background,
                    ),
                    setting(
                        t().check_frequency,
                        t().frequency_description,
                        frequency_choice(s.check_hours, s.background_checks, context),
                    ),
                    setting(t().reminders, &reminders_description(), reminders),
                ]
            }
            Group::About => self.about_cards(context),
        };
        StackPanel::new().spacing(8.0).children(cards).into()
    }

    /// The version and, beside it, how the check for a newer one stands. A newer one gets a card
    /// of its own, so nothing in this one moves when the answer arrives.
    fn version_line(&self) -> View {
        let status: View = match &self.check {
            // The newer version has a card of its own.
            _ if self.newer_version().is_some() => note(""),
            Check::NotAsked => note(""),
            Check::Asking => note(t().checking),
            Check::Answered(_) => note(t().up_to_date),
            Check::Failed => note(t().check_failed),
        };
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(12.0)
            .children((note((t().version)(VERSION)), status))
            .into()
    }

    fn about_cards(&self, context: &mut ViewContext<Self>) -> Vec<View> {
        let link = |message, label: &str| -> View {
            HyperlinkButton::new()
                .on_click(context.message(message))
                .content(label)
                .into()
        };
        // The margin lines the link texts up with the text above them.
        let repository = StackPanel::new()
            .margin(Thickness::new(-11.0, 0.0, 0.0, 0.0))
            .children((link(Message::OpenLink(REPOSITORY), REPOSITORY),));
        let legal = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .margin(Thickness::new(-11.0, 0.0, 0.0, 0.0))
            .children((
                link(Message::OpenDocument(Document::License), "MIT License"),
                link(
                    Message::OpenDocument(Document::Notices),
                    t().third_party_notices,
                ),
            ));
        let about = card_box(
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR])
                .column_spacing(16.0)
                .children((
                    Image::new()
                        .source_data(EncodedImage::new(win::icon_png()))
                        .width(64.0)
                        .height(64.0)
                        .vertical_alignment(VerticalAlignment::Top),
                    StackPanel::new().grid_column(1).spacing(2.0).children((
                        text(APP_NAME)
                            .font_size(18.0)
                            .font_weight(FontWeight::SEMI_BOLD),
                        self.version_line(),
                        text((t().developer)(DEVELOPER)),
                        repository,
                        legal,
                    )),
                )),
        );
        let mut cards = vec![about];
        if let Some(version) = self.newer_version() {
            let download = button()
                .style(ButtonStyle::Accent)
                .automation_name(t().download)
                .on_click(context.message(Message::OpenRelease))
                .content(t().download)
                .into();
            cards.push(setting(
                &(t().update_available)(version),
                &(t().update_keeps)(VERSION),
                download,
            ));
        }
        if self.confirm_uninstall {
            cards.push(card_box(
                StackPanel::new().spacing(8.0).children((
                    text(t().uninstall_prompt).font_weight(FontWeight::SEMI_BOLD),
                    text(t().uninstall_warning),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            button()
                                .on_click(context.message(Message::Uninstall))
                                .content(t().uninstall_button),
                            button()
                                .on_click(context.message(Message::AskUninstall(false)))
                                .content(t().cancel),
                        )),
                )),
            ));
        } else {
            let uninstall = button()
                .automation_name(t().uninstall)
                .on_click(context.message(Message::AskUninstall(true)))
                .content(t().uninstall_button)
                .into();
            cards.push(setting(t().uninstall_title, t().uninstall, uninstall));
        }
        cards
    }
}

/// An entry of the groups list; the chosen one has a background and an accent bar.
fn nav_item(
    group: Group,
    icon: &str,
    label: &str,
    chosen: Group,
    newer: bool,
    context: &mut ViewContext<Window>,
) -> View {
    let marked = newer && group == Group::About;
    let selected = group == chosen;
    let bar: View = if selected {
        Border::new()
            .width(3.0)
            .height(16.0)
            .corner_radius(1.5)
            .background(ThemeBrush::Accent)
            .into()
    } else {
        StackPanel::new().into()
    };
    let button = Button::new()
        .automation_name(if marked { t().about_new } else { label })
        .style(ButtonStyle::Subtle)
        .height(36.0)
        .padding(Thickness::new(0.0, 0.0, 8.0, 0.0))
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .on_click(context.message(Message::ShowGroup(group)))
        .content(
            Grid::new()
                .columns([
                    GridLength::Pixel(12.0),
                    GridLength::Pixel(28.0),
                    GridLength::Auto,
                    GridLength::STAR,
                ])
                .children((
                    bar,
                    FontIcon::new()
                        .grid_column(1)
                        .glyph(icon)
                        .font_size(16.0)
                        .horizontal_alignment(HorizontalAlignment::Left),
                    TextBlock::new()
                        .grid_column(2)
                        .text(label)
                        .vertical_alignment(VerticalAlignment::Center),
                    dot(marked)
                        .grid_column(3)
                        .horizontal_alignment(HorizontalAlignment::Right)
                        .vertical_alignment(VerticalAlignment::Center),
                )),
        );
    let back = Border::new().corner_radius(4.0);
    if selected {
        back.background(ThemeBrush::CardBackground)
            .content(button)
            .into()
    } else {
        back.content(button).into()
    }
}

fn keyed_scroller(group: Group, page: View) -> View {
    let key = format!("group-{}", group as u8);
    Grid::new()
        .keyed_children([keyed(key.as_str(), ScrollViewer::new().content(page))])
        .into()
}

/// Names the reminder steps; 0 is the "last day" of the sentence.
fn reminders_description() -> String {
    let days: Vec<_> = core::REMINDER_STEPS
        .iter()
        .filter(|&&step| step > 0)
        .map(u32::to_string)
        .collect();
    match days.split_last() {
        Some((last, days)) => (t().reminders_description)(&days.join(", "), last),
        None => String::new(),
    }
}

/// A setting as a card: name and explanation on the left, its control on the right.
fn setting(title: &str, description: &str, control: View) -> View {
    card_box(
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(16.0)
            .children((
                StackPanel::new()
                    .vertical_alignment(VerticalAlignment::Center)
                    .children((text(title), note(description))),
                Border::new()
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center)
                    .content(control),
            )),
    )
}

/// Formatted or Raw as one rounded track with a raised pill on the chosen half.
fn view_switch(raw: bool, has_sections: bool, context: &mut ViewContext<Window>) -> View {
    let segment = |icon: &str, label: &str, on: bool, enabled: bool, pick: bool| -> View {
        // A button has no selected state of its own, so the accessible name carries it.
        let name = if on {
            (t().selected)(label)
        } else {
            label.to_string()
        };
        let button = Button::new()
            .automation_name(name)
            .style(ButtonStyle::Subtle)
            .width(30.0)
            .height(26.0)
            .min_width(30.0)
            .min_height(26.0)
            .padding(Thickness::new(0.0, 0.0, 0.0, 0.0))
            .is_enabled(enabled)
            .on_click(context.message(Message::View(pick)))
            .content(FontIcon::new().glyph(icon).font_size(14.0))
            .tooltip(label);
        let pill = Border::new()
            .grid_column(i32::from(pick))
            .corner_radius(4.0)
            .border_thickness(1.0)
            .border_brush(Brush::Solid(Color::argb(0, 0, 0, 0)));
        if on {
            pill.background(ThemeBrush::CardBackground)
                .border_brush(ThemeBrush::CardStroke)
                .content(button)
                .into()
        } else {
            pill.content(button).into()
        }
    };
    let halves = (
        segment(glyph::FORMATTED, t().formatted, !raw, has_sections, false),
        segment(glyph::RAW, t().raw, raw, true, true),
    );
    let track = Border::new()
        .background(ThemeBrush::CardStroke)
        .corner_radius(5.0)
        .padding(Thickness::new(2.0, 2.0, 2.0, 2.0))
        .content(
            Grid::new()
                .columns([GridLength::Auto, GridLength::Auto])
                .column_spacing(2.0)
                .children(halves),
        );
    // Opaque underneath, because text passes below the control.
    Border::new()
        .horizontal_alignment(HorizontalAlignment::Right)
        .vertical_alignment(VerticalAlignment::Top)
        .margin(Thickness::new(0.0, 12.0, 16.0, 0.0))
        .background(ThemeBrush::SolidBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(1.0)
        .corner_radius(6.0)
        .content(track)
        .into()
}

/// One of the two sources. A toggle button reports its state to screen readers.
fn choice(label: &str, column: i32, on: bool, pick: Callback<()>) -> View {
    ToggleButton::new()
        .grid_column(column)
        .height(32.0)
        .is_checked(Some(on))
        .on_is_checked_changed(move |_: Option<bool>| pick.call(()))
        .content(label)
        .into()
}

fn record_view(page: &RecordPage, context: &mut ViewContext<Window>) -> View {
    let raw = page.shows_raw();
    let has_sections = page.record().is_none_or(|r| !r.sections.is_empty());
    let heading = Grid::new()
        .columns([GridLength::Auto, GridLength::STAR])
        .column_spacing(8.0)
        .children((
            icon_button(
                glyph::BACK,
                t().back_to_list,
                0,
                context.message(Message::CloseRecord),
            ),
            text(page.title())
                .grid_column(1)
                .font_size(18.0)
                .font_weight(FontWeight::SEMI_BOLD)
                .vertical_alignment(VerticalAlignment::Center)
                .automation_heading_level(AutomationHeadingLevel::Level2),
        ));
    let sources = Grid::new()
        .columns([
            GridLength::Auto,
            GridLength::Auto,
            GridLength::STAR,
            GridLength::Auto,
        ])
        .column_spacing(4.0)
        .children((
            choice(
                "WHOIS",
                0,
                page.source == RecordSource::Whois,
                context.message(Message::Source(RecordSource::Whois)),
            ),
            choice(
                "RDAP",
                1,
                page.source == RecordSource::Rdap,
                context.message(Message::Source(RecordSource::Rdap)),
            ),
            button()
                .grid_column(3)
                .is_enabled(page.record().is_some())
                .on_click(context.message(Message::Copy))
                .content(t().copy),
        ));
    let status = match page.copied {
        Some(true) => note(t().copied),
        Some(false) => critical(t().copy_failed_clipboard),
        None => match page.record() {
            Some(record) => note((t().record_server)(&record.server)),
            None => StackPanel::new().into(),
        },
    };
    // The inset belongs to the content, so that the scroll bars sit at the card's edges.
    let inset = |content: View| -> View {
        Border::new()
            .padding(Thickness::new(16.0, 16.0, 16.0, 16.0))
            .content(content)
            .into()
    };
    let body: View = match &page.result {
        None => inset(
            StackPanel::new()
                .spacing(8.0)
                .children((
                    ProgressRing::new()
                        .is_active(true)
                        .automation_name(t().loading),
                    note(t().loading),
                ))
                .into(),
        ),
        // Short in place; the reason on demand.
        Some(Err(error)) => inset(critical_tip(t().record_failed, error)),
        Some(Ok(record)) if raw => ScrollViewer::new()
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .content(inset(
                TextBlock::new()
                    .text(&record.raw)
                    .font_family("Consolas")
                    .font_size(12.5)
                    .is_text_selection_enabled(true)
                    .text_wrapping(TextWrapping::NoWrap)
                    .into(),
            ))
            .into(),
        Some(Ok(record)) => ScrollViewer::new()
            .content(inset(sections_view(record)))
            .into(),
    };
    // The view switch floats over the content and stays put while the text scrolls beneath it.
    let card = Border::new()
        .background(ThemeBrush::CardBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(1.0)
        .corner_radius(8.0)
        .content(Grid::new().children((
            // Keyed, so that each view starts at its own top.
            Grid::new().keyed_children([keyed(if raw { "raw" } else { "formatted" }, body)]),
            view_switch(raw, has_sections, context),
        )));
    Grid::new()
        .margin(Thickness::new(20.0, 12.0, 20.0, 12.0))
        .rows([
            GridLength::Auto,
            GridLength::Auto,
            GridLength::Auto,
            GridLength::STAR,
        ])
        .row_spacing(8.0)
        .children((
            heading,
            Border::new().grid_row(1).content(sources),
            Border::new().grid_row(2).content(status),
            Border::new().grid_row(3).content(card),
        ))
        .into()
}

/// A license text, laid out like the full record.
fn document_view(document: Document, context: &mut ViewContext<Window>) -> View {
    let title = match document {
        Document::License => "MIT License",
        Document::Notices => t().third_party_notices,
    };
    let heading = Grid::new()
        .columns([GridLength::Auto, GridLength::STAR])
        .column_spacing(8.0)
        .children((
            icon_button(
                glyph::BACK,
                t().group_about,
                0,
                context.message(Message::CloseDocument),
            ),
            text(title)
                .grid_column(1)
                .font_size(18.0)
                .font_weight(FontWeight::SEMI_BOLD)
                .vertical_alignment(VerticalAlignment::Center)
                .automation_heading_level(AutomationHeadingLevel::Level2),
        ));
    let selectable = |content: &str| text(content).is_text_selection_enabled(true);
    let blocks = notices::blocks(document)
        .into_iter()
        .enumerate()
        .map(|(index, block)| {
            let view: View = match block {
                Block::Heading(title) => selectable(&title)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .margin(Thickness::new(0.0, 8.0, 0.0, 0.0))
                    .into(),
                Block::Paragraph(content) => selectable(&content).into(),
                Block::Literal(content) => selectable(&content)
                    .font_family("Consolas")
                    .font_size(12.5)
                    .into(),
            };
            keyed(index.to_string().as_str(), view)
        });
    // As on the record page, the inset is inside so that the scroll bar sits at the card's edge.
    let body = ScrollViewer::new().content(
        Border::new()
            .padding(Thickness::new(16.0, 16.0, 16.0, 16.0))
            .content(StackPanel::new().spacing(8.0).keyed_children(blocks)),
    );
    let card = Border::new()
        .background(ThemeBrush::CardBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(1.0)
        .corner_radius(8.0)
        // Keyed, so that each text starts at its own top.
        .content(Grid::new().keyed_children([keyed(title, body)]));
    Grid::new()
        .margin(Thickness::new(20.0, 12.0, 20.0, 12.0))
        .rows([GridLength::Auto, GridLength::STAR])
        .row_spacing(8.0)
        .children((heading, Border::new().grid_row(1).content(card)))
        .into()
}

/// The same surface as a domain card.
fn card_box(content: impl Into<View>) -> View {
    Border::new()
        .background(ThemeBrush::CardBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(1.0)
        .corner_radius(8.0)
        .padding(Thickness::new(16.0, 16.0, 16.0, 16.0))
        .content(content)
        .into()
}

/// A short failure message with the full reason in its tooltip and accessible name.
fn critical_tip(short: &str, reason: &str) -> View {
    Border::new()
        .horizontal_alignment(HorizontalAlignment::Left)
        .vertical_alignment(VerticalAlignment::Top)
        .content(
            text(short)
                .foreground(ThemeBrush::SystemCritical)
                .automation_name(format!("{short}: {reason}"))
                .tooltip(reason),
        )
        .into()
}

fn sections_view(record: &FullRecord) -> View {
    let value = |content: &str| text(content).is_text_selection_enabled(true).grid_column(1);
    let sections: Vec<_> = record
        .sections
        .iter()
        .enumerate()
        .map(|(index, section)| {
            let rows: Vec<_> = section
                .rows
                .iter()
                .enumerate()
                .map(|(row, (label, content))| {
                    let line = Grid::new()
                        .columns([
                            GridLength::Pixel(LABEL_WIDTH * win::text_scale()),
                            GridLength::STAR,
                        ])
                        .column_spacing(12.0)
                        .children((text(label).opacity(0.7), value(content)));
                    keyed(row, line)
                })
                .collect();
            let block = StackPanel::new().spacing(4.0).children((
                text(&section.title)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .automation_heading_level(AutomationHeadingLevel::Level3),
                StackPanel::new().spacing(4.0).keyed_children(rows),
            ));
            keyed(index, block)
        })
        .collect();
    StackPanel::new()
        .spacing(16.0)
        .keyed_children(sections)
        .into()
}

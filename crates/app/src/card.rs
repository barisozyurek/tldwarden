//! One domain in the list: a single row of fixed height, its columns aligned across the cards.

use crate::locales::t;
use crate::ui::{Message, button, glyph};
use tldwarden_core::{self as core, Domain, Registration, Timestamp};
use windows_reactor::*;

/// Height of every card at 100% text size, in every state.
pub const HEIGHT: f64 = 68.0;
/// Widths of the fixed columns at 100% text size; the name takes the rest.
const DATE_WIDTH: f64 = 88.0;
const REMAINING_WIDTH: f64 = 156.0;
const GAP: f64 = 10.0;
/// Room for the failure mark left of the refresh button, reserved on every card.
const MARK_WIDTH: f64 = 20.0;
/// From this many days left the time left asks for attention.
const URGENT_DAYS: i64 = 30;
/// En dash: a value that is not known.
const MISSING: &str = "\u{2013}";
/// Lets the gaps between texts take a double click.
const TRANSPARENT: Brush = Brush::Solid(Color::argb(0, 0, 0, 0));

pub struct CardState {
    /// A lookup is waiting or running.
    pub busy: bool,
    pub confirm_remove: bool,
    pub height: f64,
}

/// A single line that ends in an ellipsis.
fn line(content: &str, size: f64) -> TextBlock {
    TextBlock::new()
        .text(content)
        .font_size(size)
        .max_lines(1)
        .text_wrapping(TextWrapping::NoWrap)
        .text_trimming(TextTrimming::CharacterEllipsis)
        .vertical_alignment(VerticalAlignment::Center)
}

/// Lines stacked in the middle of the card's height.
fn stack(column: i32, lines: impl IntoViews) -> View {
    StackPanel::new()
        .grid_column(column)
        .vertical_alignment(VerticalAlignment::Center)
        .children(lines)
        .into()
}

/// The domain name over its status and registrar.
fn name_block(domain: &Domain, display: &str) -> View {
    let name = line(display, 15.0)
        .font_weight(FontWeight::SEMI_BOLD)
        .tooltip(display);
    let below = match &domain.result {
        None => t().never_checked.to_string(),
        // The right side already says that it is available.
        Some(r) if r.registration == Registration::Available => return stack(0, (name,)),
        Some(r) => {
            let status = match r.registration {
                Registration::Unknown => t().unknown,
                _ => t().registered,
            };
            match &r.registrar {
                Some(registrar) => format!("{status} \u{b7} {registrar}"),
                None => status.to_string(),
            }
        }
    };
    let below = line(&below, 12.0).opacity(0.7).tooltip(&below);
    stack(0, (name, below))
}

/// A small label above a date; the full date is in the tooltip.
fn date_block(column: i32, label: &str, time: Option<Timestamp>, explains: Option<&str>) -> View {
    let heading = line(label, 12.0).opacity(0.7);
    let heading: View = match explains {
        Some(explains) => heading.tooltip(explains),
        None => heading.into(),
    };
    let value: View = match time {
        Some(time) => line(&core::format_date_short(time), 13.0).tooltip(core::format_date(time)),
        None => line(MISSING, 13.0).into(),
    };
    stack(column, (heading, value))
}

/// The time left over the expiry date; near or past the date it asks for attention.
fn remaining_block(column: i32, domain: &Domain) -> View {
    let result = domain.result.as_ref();
    if result.is_some_and(|r| r.registration == Registration::Available) {
        let label = line(t().available, 13.0).font_weight(FontWeight::SEMI_BOLD);
        return stack(column, (label,));
    }
    let Some(expires) = result.and_then(|r| r.expires) else {
        return stack(column, (line(t().no_expiry, 13.0).opacity(0.7),));
    };
    let (label, urgent) = match core::days_left(expires, core::now()) {
        d if d < 0 => ((t().expired_ago)(-d), true),
        0 => (t().expires_today.to_string(), true),
        d => ((t().days_left)(d), d <= URGENT_DAYS),
    };
    let brush = if urgent {
        ThemeBrush::SystemCritical
    } else {
        ThemeBrush::PrimaryText
    };
    let text = line(&label, 13.0)
        .font_weight(FontWeight::SEMI_BOLD)
        .foreground(brush);
    let first: View = if urgent {
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .children((
                FontIcon::new()
                    .glyph(glyph::WARNING)
                    .font_size(12.0)
                    .foreground(brush),
                text,
            ))
            .into()
    } else {
        text.into()
    };
    let date = line(&core::format_date_short(expires), 12.0)
        .opacity(0.7)
        .tooltip(core::format_date(expires));
    stack(column, (first, date))
}

/// The mark of a failed lookup: the reason and the last success are in its tooltip and name.
fn failure_mark(domain: &Domain, busy: bool) -> View {
    let Some(error) = domain.last_error.as_ref().filter(|_| !busy) else {
        return StackPanel::new().into();
    };
    let tried = domain
        .last_attempt
        .map(core::format_datetime)
        .unwrap_or_default();
    let success = domain.last_success.map_or_else(
        || t().never_checked.to_string(),
        |time| (t().last_checked)(&core::format_datetime(time)),
    );
    let details = format!("{}\n{success}", (t().last_attempt_failed)(&tried, error));
    FontIcon::new()
        .glyph(glyph::WARNING)
        .font_size(14.0)
        .foreground(ThemeBrush::SystemCritical)
        .automation_name(&details)
        .tooltip(&details)
}

/// Refresh, which tells when it last succeeded; a ring of the same size while it runs.
fn refresh_button<C>(domain: &Domain, busy: bool, context: &mut ViewContext<C>) -> View
where
    C: Component<Message = Message>,
{
    if busy {
        let ring = ProgressRing::new()
            .is_active(true)
            .width(16.0)
            .height(16.0)
            .min_width(16.0)
            .min_height(16.0)
            .automation_name(t().checking)
            .tooltip(t().checking);
        return Border::new().width(32.0).height(32.0).content(ring).into();
    }
    let checked = domain.last_success.map_or_else(
        || t().never_checked.to_string(),
        |time| (t().last_checked)(&core::format_datetime(time)),
    );
    let tip = format!("{} \u{b7} {checked}", t().refresh);
    let name = domain.name.clone();
    Button::new()
        .automation_name((t().refresh_label)(&core::display_domain(&name)))
        .automation_help_text(&tip)
        .style(ButtonStyle::Subtle)
        .width(32.0)
        .height(32.0)
        .padding(Thickness::new(0.0, 0.0, 0.0, 0.0))
        .on_click(context.callback(move |()| Message::Refresh(name.clone())))
        .content(FontIcon::new().glyph(glyph::REFRESH).font_size(16.0))
        .tooltip(tip)
}

/// "More": a flyout with the less frequent actions.
fn more_button<C>(domain: &Domain, context: &mut ViewContext<C>) -> View
where
    C: Component<Message = Message>,
{
    let display = core::display_domain(&domain.name);
    let entry = |icon: &str, label: &str, message: Message| -> View {
        Button::new()
            .automation_name(label)
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Left)
            .on_click(context.message(message))
            .content(
                Grid::new()
                    .columns([GridLength::Pixel(28.0), GridLength::Auto])
                    .children((
                        FontIcon::new()
                            .glyph(icon)
                            .font_size(14.0)
                            .horizontal_alignment(HorizontalAlignment::Left),
                        TextBlock::new().grid_column(1).text(label),
                    )),
            )
            .into()
    };
    let list = StackPanel::new().spacing(2.0).children((
        entry(
            glyph::DOCUMENT,
            t().full_record,
            Message::OpenRecord(domain.name.clone()),
        ),
        entry(
            glyph::DELETE,
            t().remove,
            Message::AskRemove(Some(domain.name.clone())),
        ),
    ));
    Button::new()
        .automation_name((t().more_label)(&display))
        .style(ButtonStyle::Subtle)
        .width(32.0)
        .height(32.0)
        .padding(Thickness::new(0.0, 0.0, 0.0, 0.0))
        .content(FontIcon::new().glyph(glyph::MORE).font_size(16.0))
        .tooltip(t().more)
        .flyout_with(Flyout::rich(list).placement(FlyoutPlacement::BottomEdgeAlignedRight))
}

pub fn card<C>(domain: &Domain, state: CardState, context: &mut ViewContext<C>) -> View
where
    C: Component<Message = Message>,
{
    let name = domain.name.clone();
    let display = core::display_domain(&name);
    // The columns grow with the Windows text size, like the height.
    let scale = state.height / HEIGHT;
    let inside: View = if state.confirm_remove {
        Grid::new()
            .margin(Thickness::new(16.0, 0.0, 16.0, 0.0))
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                line(&format!("{display}: {}", t().confirm_remove), 14.0).tooltip(&display),
                button()
                    .grid_column(1)
                    .automation_name((t().confirm_remove_label)(&display))
                    .on_click(context.callback({
                        let name = name.clone();
                        move |()| Message::Remove(name.clone())
                    }))
                    .content(t().remove),
                button()
                    .grid_column(2)
                    .on_click(context.message(Message::AskRemove(None)))
                    .content(t().cancel),
            ))
            .into()
    } else {
        let result = domain.result.as_ref();
        let facts = Grid::new()
            .columns([
                GridLength::STAR,
                GridLength::Pixel(DATE_WIDTH * scale),
                GridLength::Pixel(DATE_WIDTH * scale),
                GridLength::Pixel(REMAINING_WIDTH * scale),
            ])
            .column_spacing(GAP)
            .children((
                name_block(domain, &display),
                date_block(
                    1,
                    t().registered_label,
                    result.and_then(|r| r.registered_on),
                    None,
                ),
                date_block(
                    2,
                    t().updated_label,
                    result.and_then(|r| r.updated_on),
                    Some(t().updated_tooltip),
                ),
                remaining_block(3, domain),
            ));
        let actions = Grid::new()
            .grid_column(1)
            .margin(Thickness::new(GAP, 0.0, 16.0, 0.0))
            .vertical_alignment(VerticalAlignment::Center)
            .columns([
                GridLength::Pixel(MARK_WIDTH),
                GridLength::Auto,
                GridLength::Auto,
            ])
            .children((
                Border::new()
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .vertical_alignment(VerticalAlignment::Center)
                    .content(failure_mark(domain, state.busy)),
                Border::new()
                    .grid_column(1)
                    .content(refresh_button(domain, state.busy, context)),
                Border::new()
                    .grid_column(2)
                    .content(more_button(domain, context)),
            ));
        let open = context.callback(move |()| Message::OpenRecord(name.clone()));
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                // A double click beside the buttons opens the full record.
                Border::new()
                    .background(TRANSPARENT)
                    .padding(Thickness::new(16.0, 0.0, 0.0, 0.0))
                    .on_double_tapped(open)
                    .content(facts),
                actions,
            ))
            .into()
    };
    Border::new()
        .height(state.height)
        .background(ThemeBrush::CardBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(1.0)
        .corner_radius(8.0)
        .content(inside)
        .into()
}

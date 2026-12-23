use super::{Control, Custom, Pane, Row, When, row};

pub(super) const OPEN_LINKS: Row = row("tabs.openLinksInLittleArdia", Pane::Tabs, "Links", "Open links from other apps in Little Ardia", Control::Custom(Custom::LinksInLittleArdia))
.says("⌘O moves the page to Ardia. Closing the window discards it.")
.keys("little ardia little arc arc little window small window mini window external links links from other apps open links discord slack mail messages");

pub(super) const OPENS_NEW_TAB_LINKS: Row = row(
    "tabs.littleArdiaOpensNewTabLinks",
    Pane::Tabs,
    "Links",
    "Keep new-tab links inside a Little Ardia window",
    Control::Toggle("littleArdiaOpensNewTabLinks"),
)
.says("New-tab links load in place. ⌘-click still opens behind.")
.keys("target blank new tab links inside little ardia load right there behind command click");

pub(super) const SHORTCUT_FROM_ANY_APP: Row = row("tabs.littleArdiaShortcutFromAnyApp", Pane::Tabs, "Links", "Shortcut opens Little Ardia from other apps", Control::Toggle("littleArdiaShortcutFromAnyApp"))
.says("Its shortcut works while another app is in front.")
.keys("global shortcut global hotkey hotkey shortcut any app other apps system wide option command n new little ardia window in front")
.when(When::GlobalShortcut, "");

pub(super) const STAYS_ON_TOP: Row = row("tabs.littleArdiaStaysOnTop", Pane::Tabs, "Links", "Keep Little Ardia on top of other windows", Control::Toggle("littleArdiaStaysOnTop"))
.says("Off, new Little Ardia windows go behind the app you click.")
.keys("always on top float floating in front stays on top keep window on top behind little arc little ardia normal window focus")
.when(When::KeepOnTop, "");

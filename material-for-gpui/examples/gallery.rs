use std::time::{Duration, Instant};

use gpui::{
    App, Application, Bounds, Context, Entity, SharedString, Window, WindowBounds, WindowOptions,
    div, prelude::*, px, size,
};
use material_for_gpui::{Assets, init, prelude::*};

const SEEDS: [u32; 7] = [
    0x6750A4, 0xB3261E, 0x006A60, 0x0B57D0, 0xE8A100, 0x8E24AA, 0x808080,
];
const VARIANTS: [Variant; 4] = [
    Variant::TonalSpot,
    Variant::Vibrant,
    Variant::Expressive,
    Variant::Neutral,
];

struct Gallery {
    password: Entity<TextField>,
    notes: Entity<TextField>,
    with_icons: Entity<TextField>,
    limited: Entity<TextField>,
    variant_idx: usize,
    card_field: Entity<TextField>,
    name: Entity<TextField>,
    email: Entity<TextField>,
    radio: usize,
    dialog: bool,
    menu: bool,
    snackbar: bool,
    snack_gen: u32,
    search: Entity<TextField>,
    seg: usize,
    seg_multi: Vec<usize>,
    chips: Vec<&'static str>,
    sheet: bool,
    drawer: bool,
    drawer_sel: usize,
    list_sel: usize,
    tab: usize,
    tab2: usize,
    nav: usize,
    slider: Entity<Slider>,
    stepped: Entity<Slider>,
    last_action: SharedString,
    dark: bool,
    switch_on: bool,
    checked: bool,
    chip_selected: bool,
    clicks: u32,
    liked: bool,
    toggled: bool,
    dropdown: Entity<Dropdown>,
    dropdown2: Entity<Dropdown>,
    date: Entity<DatePicker>,
    time: Entity<TimePicker>,
    side_sheet: bool,
    appbar_menu: bool,
    // outside clicks that close a menu also land on its trigger; ignore the click that follows
    menu_closed_at: Option<Instant>,
    appbar_menu_closed_at: Option<Instant>,
    card_clicks: u32,
    banner: bool,
}

/// True when a click on a menu's trigger should be ignored because the same click just
/// dismissed the menu (otherwise it would reopen immediately).
fn just_closed(at: Option<Instant>) -> bool {
    at.is_some_and(|t| t.elapsed() < Duration::from_millis(250))
}

impl Gallery {
    fn section(title: &'static str, cx: &App) -> gpui::Div {
        div().flex().flex_col().gap_3().child(
            div()
                .type_style(type_scale::TITLE_MEDIUM)
                .text_color(cx.theme().colors.primary)
                .child(title),
        )
    }
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let clicks_label: SharedString = format!("Clicked {} times", self.clicks).into();
        let view = cx.entity();

        // Outer element is fixed to the window so overlays (snackbar, dialog) stay
        // anchored to the viewport; only the inner element scrolls.
        div()
            .relative()
            .size_full()
            .bg(c.surface)
            .text_color(c.on_surface)
            .child(
        div()
            .id("root")
            .size_full()
            .overflow_y_scroll()
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(24.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().type_style(type_scale::HEADLINE_MEDIUM).child("Material You for GPUI"))
                    .child(
                        div().flex().items_center().gap_2().child("Dark").child(
                            Switch::new("dark", self.dark).on_change(cx.listener(
                                |this, on: &bool, _, cx| {
                                    this.dark = *on;
                                    let mode = if *on { ThemeMode::Dark } else { ThemeMode::Light };
                                    let t = cx.theme().with_mode(mode);
                                    cx.set_global(t);
                                    cx.notify();
                                },
                            )),
                        ),
                    ),
            )
            .child(
                // theme controls: seed color swatches and the color algorithm
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_4()
                    .child(div().type_style(type_scale::LABEL_LARGE).child("Seed"))
                    .child(div().flex().items_center().gap_2().children(
                        SEEDS.iter().enumerate().map(|(i, &seed)| {
                            let current = cx.theme().seed == seed;
                            div()
                                .id(("seed", i))
                                .size(px(28.0))
                                .rounded(px(14.0))
                                .bg(gpui::rgb(seed))
                                .border_2()
                                .border_color(if current { c.on_surface } else { gpui::transparent_black() })
                                .cursor_pointer()
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    let theme = cx.theme().with_seed(seed);
                                    cx.set_global(theme);
                                    cx.notify();
                                }))
                        }),
                    ))
                    .child(div().type_style(type_scale::LABEL_LARGE).child("Variant"))
                    .child(
                        div().w(px(420.0)).child(
                            SegmentedButton::new("variant")
                                .segment(Segment::new("TonalSpot"))
                                .segment(Segment::new("Vibrant"))
                                .segment(Segment::new("Expressive"))
                                .segment(Segment::new("Neutral"))
                                .selected([self.variant_idx])
                                .on_select(cx.listener(|this, i: &usize, _, cx| {
                                    this.variant_idx = *i;
                                    let theme = cx.theme().with_variant(VARIANTS[*i]);
                                    cx.set_global(theme);
                                    cx.notify();
                                })),
                        ),
                    ),
            )
            .child(
                Self::section("Buttons", cx)
                    .child(
                        div()
                            .flex()
                            .gap_3()
                            .child(Button::new("b1", "Filled").on_click(cx.listener(|this, _, _, cx| {
                                this.clicks += 1;
                                cx.notify();
                            })))
                            .child(Button::new("b2", "Tonal").tonal())
                            .child(Button::new("b3", "Elevated").elevated())
                            .child(Button::new("b4", "Outlined").outlined())
                            .child(Button::new("b5", "Text").text())
                            .child(Button::new("b6", "With icon").icon(IconName::Add))
                            .child(Button::new("b7", "Disabled").disabled(true)),
                    )
                    .child(div().type_style(type_scale::BODY_MEDIUM).child(clicks_label)),
            )
            .child(
                Self::section("Icon buttons", cx).child(
                    div()
                        .flex()
                        .gap_3()
                        .child(IconButton::new("i1", IconName::Favorite).tooltip("Favorite").selected(self.liked).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.liked = !this.liked;
                                cx.notify();
                            }),
                        ))
                        .child(IconButton::new("i2", IconName::Add).variant(IconButtonVariant::Filled))
                        .child(IconButton::new("i3", IconName::Add).variant(IconButtonVariant::Tonal))
                        .child(IconButton::new("i4", IconName::Add).variant(IconButtonVariant::Outlined)),
                ),
            )
            .child(
                Self::section("Expressive buttons (size, shape, toggle)", cx)
                    .child(
                        div().flex().items_center().gap_3().children(
                            ButtonSize::ALL.map(|size| {
                                Button::new(("round", size as usize), format!("{size:?}"))
                                    .size(size)
                                    .shape(ButtonShape::Round)
                            }),
                        ),
                    )
                    .child(
                        div().flex().items_center().gap_3().children(
                            ButtonSize::ALL.map(|size| {
                                Button::new(("square", size as usize), format!("{size:?}"))
                                    .tonal()
                                    .size(size)
                                    .shape(ButtonShape::Square)
                            }),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                Button::new("toggle", "Toggle: swaps shape when selected")
                                    .shape(ButtonShape::Round)
                                    .selected(self.toggled)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggled = !this.toggled;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                IconButton::new("icon-toggle", IconName::Favorite)
                                    .variant(IconButtonVariant::Filled)
                                    .size(ButtonSize::Medium)
                                    .shape(ButtonShape::Round)
                                    .selected(self.toggled)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggled = !this.toggled;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                Self::section("Floating toolbar", cx).child(
                    FloatingToolbar::new().children([
                        IconButton::new("tb1", IconName::Edit).tooltip("Edit"),
                        IconButton::new("tb2", IconName::Copy).tooltip("Copy"),
                        IconButton::new("tb3", IconName::Delete).tooltip("Delete"),
                        IconButton::new("tb4", IconName::MoreVert).tooltip("More"),
                    ]),
                ),
            )
            .child(
                Self::section("Selection controls", cx).child(
                    div()
                        .flex()
                        .items_center()
                        .gap_4()
                        .child(Switch::new("s1", self.switch_on).on_change(cx.listener(
                            |this, on: &bool, _, cx| {
                                this.switch_on = *on;
                                cx.notify();
                            },
                        )))
                        .child(Switch::new("s2", true).disabled(true))
                        .child(Checkbox::new("c1", self.checked).on_change(cx.listener(
                            |this, on: &bool, _, cx| {
                                this.checked = *on;
                                cx.notify();
                            },
                        )))
                        .child(Checkbox::new("c2", false).disabled(true))
                        .child(Chip::new("ch1", "Filter").selected(self.chip_selected).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.chip_selected = !this.chip_selected;
                                cx.notify();
                            }),
                        ))
                        .child(Chip::new("ch2", "Assist").icon(IconName::Add)),
                ),
            )
            .child(
                Self::section("Text fields", cx).child(
                    div()
                        .flex()
                        .gap_4()
                        .child(div().w(px(260.0)).child(self.name.clone()))
                        .child(div().w(px(260.0)).child(self.email.clone())),
                ),
            )
            .child(
                Self::section("Text field features", cx)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .gap_4()
                            .child(div().w(px(260.0)).child(self.password.clone()))
                            .child(div().w(px(260.0)).child(self.with_icons.clone()))
                            .child(div().w(px(260.0)).child(self.limited.clone())),
                    )
                    .child(div().w(px(540.0)).child(self.notes.clone())),
            )
            .child(
                Self::section("Radio, progress, FAB", cx).child(
                    div()
                        .flex()
                        .items_center()
                        .gap_4()
                        .children((0..3usize).map(|i| {
                            let view = view.clone();
                            Radio::new(("radio", i), self.radio == i).on_select(move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.radio = i;
                                    cx.notify();
                                })
                            })
                        }))
                        .child(div().w(px(140.0)).child(LinearProgress::determinate(0.6)))
                        .child(div().w(px(140.0)).child(LinearProgress::indeterminate()))
                        .child(Fab::new("fab", IconName::Add))
                        .child(Fab::new("fab2", IconName::Favorite).label("Extended"))
                        .child(Button::new("open-dialog", "Show dialog").tonal().on_click(
                            cx.listener(|this, _, _, cx| {
                                this.dialog = true;
                                cx.notify();
                            }),
                        )),
                ),
            )
            .child(
                Self::section("Menu and sliders", cx).child(
                    div()
                        .flex()
                        .items_center()
                        .gap_6()
                        .child(
                            div()
                                .relative()
                                .child(IconButton::new("menu-btn", IconName::MoreVert).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        if !just_closed(this.menu_closed_at) {
                                            this.menu = !this.menu;
                                            cx.notify();
                                        }
                                    }),
                                ))
                                .child({
                                    let item = |id: &'static str, label: &'static str, icon, trailing: &'static str| {
                                        MenuItem::new(id, label).icon(icon).trailing(trailing).on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.menu = false;
                                                this.last_action = label.into();
                                                cx.notify();
                                            }),
                                        )
                                    };
                                    let dismiss_view = view.clone();
                                    // always rendered and driven by `.open(..)`, so it animates out too
                                    Menu::new()
                                        .open(self.menu)
                                        .item(item("m-edit", "Edit", IconName::Edit, "Ctrl+E"))
                                        .item(item("m-copy", "Copy", IconName::Copy, "Ctrl+C"))
                                        .divider()
                                        .item(item("m-del", "Delete", IconName::Delete, ""))
                                        .item(MenuItem::new("m-dis", "Disabled").disabled(true))
                                        .on_dismiss(move |_, cx| {
                                            dismiss_view.update(cx, |this, cx| {
                                                if this.menu {
                                                    this.menu = false;
                                                    this.menu_closed_at = Some(Instant::now());
                                                    cx.notify();
                                                }
                                            })
                                        })
                                }),
                        )
                        .child(div().type_style(type_scale::BODY_MEDIUM).child(format!("Last: {}", self.last_action)))
                        .child(div().w(px(220.0)).child(self.slider.clone()))
                        .child(div().w(px(220.0)).child(self.stepped.clone()))
                        .child(div().type_style(type_scale::BODY_MEDIUM).child(format!(
                            "{:.0}% / {:.0}",
                            self.slider.read(cx).get() * 100.0,
                            self.stepped.read(cx).get()
                        ))),
                ),
            )
            .child(
                Self::section("Tabs", cx)
                    .child(
                        div().w(px(520.0)).child(
                            Tabs::new("tabs1")
                                .tab(Tab::new("Flights").icon(IconName::Home))
                                .tab(Tab::new("Trips").icon(IconName::Search))
                                .tab(Tab::new("Explore").icon(IconName::Favorite))
                                .selected(self.tab)
                                .on_select(cx.listener(|this, i: &usize, _, cx| {
                                    this.tab = *i;
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(
                        div().w(px(520.0)).child(
                            Tabs::new("tabs2")
                                .secondary()
                                .tab(Tab::new("Overview"))
                                .tab(Tab::new("Specs"))
                                .tab(Tab::new("Reviews"))
                                .selected(self.tab2)
                                .on_select(cx.listener(|this, i: &usize, _, cx| {
                                    this.tab2 = *i;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
            .child(
                Self::section("Navigation rail and bar", cx).child(
                    div()
                        .flex()
                        .gap_6()
                        .child(
                            div().h(px(300.0)).border_1().border_color(c.outline_variant).child(
                                NavigationRail::new("rail")
                                    .header(Fab::new("rail-fab", IconName::Edit).size(FabSize::Small))
                                    .item(NavItem::new(IconName::Home, "Home"))
                                    .item(NavItem::new(IconName::Search, "Search"))
                                    .item(NavItem::new(IconName::Person, "Profile"))
                                    .selected(self.nav)
                                    .on_select(cx.listener(|this, i: &usize, _, cx| {
                                        this.nav = *i;
                                        cx.notify();
                                    })),
                            ),
                        )
                        .child(
                            div().w(px(420.0)).h(px(80.0)).border_1().border_color(c.outline_variant).child(
                                NavigationBar::new("bar")
                                    .item(NavItem::new(IconName::Home, "Home"))
                                    .item(NavItem::new(IconName::Search, "Search"))
                                    .item(NavItem::new(IconName::Settings, "Settings"))
                                    .item(NavItem::new(IconName::Person, "Profile"))
                                    .selected(self.nav)
                                    .on_select(cx.listener(|this, i: &usize, _, cx| {
                                        this.nav = *i;
                                        cx.notify();
                                    })),
                            ),
                        ),
                ),
            )
            .child(
                Self::section("App bars, lists, badges", cx).child(
                    div()
                        .flex()
                        .gap_6()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .w(px(420.0))
                                .child(
                                    div().border_1().border_color(c.outline_variant).child(
                                        TopAppBar::new("Inbox")
                                            .navigation(IconButton::new("tb-nav", IconName::Home))
                                            .action(IconButton::new("tb-search", IconName::Search).tooltip("Search"))
                                            .action(
                                                // overflow menu: wrap the trigger in a `relative()` element
                                                div()
                                                    .relative()
                                                    .child(IconButton::new("tb-more", IconName::MoreVert).on_click(
                                                        cx.listener(|this, _, _, cx| {
                                                            if !just_closed(this.appbar_menu_closed_at) {
                                                                this.appbar_menu = !this.appbar_menu;
                                                                cx.notify();
                                                            }
                                                        }),
                                                    ))
                                                    .child({
                                                        let pick = |id: &'static str, label: &'static str| {
                                                            MenuItem::new(id, label).on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.appbar_menu = false;
                                                                    this.last_action = label.into();
                                                                    cx.notify();
                                                                },
                                                            ))
                                                        };
                                                        let dismiss_view = view.clone();
                                                        Menu::new()
                                                            .open(self.appbar_menu)
                                                            .item(pick("tb-m1", "Mark all read"))
                                                            .item(pick("tb-m2", "Settings"))
                                                            .on_dismiss(move |_, cx| {
                                                                dismiss_view.update(cx, |this, cx| {
                                                                    if this.appbar_menu {
                                                                        this.appbar_menu = false;
                                                                        this.appbar_menu_closed_at = Some(Instant::now());
                                                                        cx.notify();
                                                                    }
                                                                })
                                                            })
                                                    }),
                                            ),
                                    ),
                                )
                                .child(
                                    div().border_1().border_color(c.outline_variant).child(
                                        TopAppBar::new("Medium title")
                                            .variant(TopAppBarVariant::Medium)
                                            .navigation(IconButton::new("tb2-nav", IconName::Home)),
                                    ),
                                ),
                        )
                        .child(
                            div().w(px(340.0)).border_1().border_color(c.outline_variant).children(
                                (0..3usize).map(|i| {
                                    ListItem::new(("list", i), ["Alice", "Bob", "Carol"][i])
                                        .supporting(["Design review", "Lunch?", "Invoice #42"][i])
                                        .leading_icon(IconName::Person)
                                        .trailing_text(["10:24", "09:10", "Mon"][i])
                                        .selected(self.list_sel == i)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.list_sel = i;
                                            cx.notify();
                                        }))
                                }),
                            ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_4()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_6()
                                        .child(
                                            div().relative().child(Icon::new(IconName::Favorite)).child(
                                                div().absolute().top(px(-6.0)).right(px(-10.0)).child(Badge::count(3)),
                                            ),
                                        )
                                        .child(
                                            div().relative().child(Icon::new(IconName::Person)).child(
                                                div().absolute().top(px(0.0)).right(px(0.0)).child(Badge::dot()),
                                            ),
                                        )
                                        .child(
                                            div().relative().child(Icon::new(IconName::Home)).child(
                                                div().absolute().top(px(-6.0)).right(px(-16.0)).child(Badge::count(1200)),
                                            ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_4()
                                        .child(CircularProgress::determinate(0.7))
                                        .child(CircularProgress::determinate(1.0).size(px(32.0)))
                                        .child(CircularProgress::indeterminate()),
                                )
                                .child(Button::new("snack-btn", "Show snackbar").outlined().on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.snackbar = true;
                                        this.snack_gen += 1;
                                        let generation = this.snack_gen;
                                        cx.spawn(async move |this, cx| {
                                            cx.background_executor().timer(std::time::Duration::from_secs(4)).await;
                                            this.update(cx, |this, cx| {
                                                if this.snack_gen == generation {
                                                    this.snackbar = false;
                                                    cx.notify();
                                                }
                                            })
                                            .ok();
                                        })
                                        .detach();
                                        cx.notify();
                                    }),
                                )),
                        ),
                ),
            )
            .child(
                Self::section("Segmented, search, input chips, sheets", cx)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_6()
                            .child(
                                div().w(px(300.0)).child(
                                    SegmentedButton::new("seg")
                                        .segment(Segment::new("Day"))
                                        .segment(Segment::new("Week"))
                                        .segment(Segment::new("Month"))
                                        .selected([self.seg])
                                        .on_select(cx.listener(|this, i: &usize, _, cx| {
                                            this.seg = *i;
                                            cx.notify();
                                        })),
                                ),
                            )
                            .child(
                                div().w(px(220.0)).child(
                                    SegmentedButton::new("seg-multi")
                                        .segment(Segment::new("Bold").icon(IconName::Edit))
                                        .segment(Segment::new("Italic").icon(IconName::Edit))
                                        .selected(self.seg_multi.clone())
                                        .on_select(cx.listener(|this, i: &usize, _, cx| {
                                            if let Some(p) = this.seg_multi.iter().position(|x| x == i) {
                                                this.seg_multi.remove(p);
                                            } else {
                                                this.seg_multi.push(*i);
                                            }
                                            cx.notify();
                                        })),
                                ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .h(px(24.0))
                                    .child("Left")
                                    .child(Divider::vertical())
                                    .child("Right"),
                            ),
                    )
                    .child(div().w(px(420.0)).child(self.search.clone()))
                    .child(
                        div().flex().gap_2().children(self.chips.iter().enumerate().map(|(i, label)| {
                            Chip::new(("input-chip", i), *label).on_remove(cx.listener(
                                move |this, _, _, cx| {
                                    if i < this.chips.len() {
                                        this.chips.remove(i);
                                    }
                                    cx.notify();
                                },
                            ))
                        })),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_3()
                            .child(Button::new("open-sheet", "Bottom sheet").tonal().on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.sheet = true;
                                    cx.notify();
                                }),
                            ))
                            .child(Button::new("open-drawer", "Navigation drawer").tonal().on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.drawer = true;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(Divider::new())
            .child(
                Self::section("Cards", cx).child(
                    div()
                        .flex()
                        .gap_3()
                        .child(Card::new().elevated().child("Elevated card"))
                        .child(Card::new().filled().child(
                            // an outlined field on a filled card: `placed_on` keeps the label notch
                            // the card's color, in every theme
                            div().w(px(220.0)).child(self.card_field.clone()),
                        ))
                        .child(Card::new().outlined().child("Outlined card"))
                        .child(
                            Card::new()
                                .id("click-card")
                                .elevated()
                                .child(format!("Clickable card ({} clicks)", self.card_clicks))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.card_clicks += 1;
                                    cx.notify();
                                })),
                        ),
                ),
            )
            .child(Divider::new())
            .child(
                Self::section("Dropdown, date picker, time picker", cx).child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap_6()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_4()
                                .child(self.dropdown.clone())
                                .child(self.dropdown2.clone())
                                .child(div().type_style(type_scale::BODY_MEDIUM).child(format!(
                                    "Selected: {} / {}",
                                    self.dropdown.read(cx).selected_value().map_or("-".to_string(), |s| s.to_string()),
                                    self.dropdown2.read(cx).selected_value().map_or("-".to_string(), |s| s.to_string()),
                                ))),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(self.date.clone())
                                .child(div().type_style(type_scale::BODY_MEDIUM).child(
                                    match self.date.read(cx).selected_date() {
                                        Some(d) => format!("Date: {}-{:02}-{:02}", d.year, d.month, d.day),
                                        None => "Date: -".to_string(),
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(self.time.clone())
                                .child(div().type_style(type_scale::BODY_MEDIUM).child(format!(
                                    "Time: {:02}:{:02}",
                                    self.time.read(cx).hour(),
                                    self.time.read(cx).minute()
                                ))),
                        ),
                ),
            )
            .child(
                Self::section("Carousel, banner, bottom app bar, side sheet", cx)
                    .child(
                        div().w(px(640.0)).child(
                            Carousel::new("carousel")
                                .item_size(px(180.0), px(120.0))
                                .items((1..=8).map(|n| {
                                    div()
                                        .size_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .type_style(type_scale::HEADLINE_SMALL)
                                        .child(format!("Item {n}"))
                                })),
                        ),
                    )
                    .when(self.banner, |d| {
                        d.child(
                            div().w(px(640.0)).child(
                                Banner::new("banner", "Your storage is almost full. Free up space to keep syncing.")
                                    .icon(IconName::Info)
                                    .action("Dismiss", cx.listener(|this, _, _, cx| {
                                        this.banner = false;
                                        cx.notify();
                                    }))
                                    .action("Manage", |_, _, _| {}),
                            ),
                        )
                    })
                    .child(
                        div().w(px(640.0)).border_1().border_color(c.outline_variant).child(
                            BottomAppBar::new()
                                .action(IconButton::new("bab-1", IconName::Search).tooltip("Search"))
                                .action(IconButton::new("bab-2", IconName::Edit).tooltip("Edit"))
                                .action(IconButton::new("bab-3", IconName::Delete).tooltip("Delete"))
                                .fab(Fab::new("bab-fab", IconName::Add).tooltip("New")),
                        ),
                    )
                    .child(Button::new("open-side", "Open side sheet").tonal().on_click(
                        cx.listener(|this, _, _, cx| {
                            this.side_sheet = true;
                            cx.notify();
                        }),
                    )),
            )
            )
            // Overlays are always rendered and driven by `.open(..)`, so they animate out as well.
            .child({
                let close = view.clone();
                let close2 = view.clone();
                {
                    BottomSheet::new()
                        .open(self.sheet)
                        .child(div().type_style(type_scale::TITLE_MEDIUM).pb(px(8.0)).child("Share with"))
                        .child(ListItem::new("sh1", "Copy link").leading_icon(IconName::Copy))
                        .child(ListItem::new("sh2", "Edit").leading_icon(IconName::Edit))
                        .child(
                            div().flex().justify_end().pt(px(8.0)).child(
                                Button::new("sheet-close", "Close").text().on_click(move |_, _, cx| {
                                    close2.update(cx, |this, cx| {
                                        this.sheet = false;
                                        cx.notify();
                                    })
                                }),
                            ),
                        )
                        .on_dismiss(move |_, cx| {
                            close.update(cx, |this, cx| {
                                this.sheet = false;
                                cx.notify();
                            })
                        })
                }
            })
            .child({
                let close = view.clone();
                let pick = view.clone();
                {
                    NavigationDrawer::new("drawer")
                        .open(self.drawer)
                        .headline("Mail")
                        .item(DrawerItem::new(IconName::Home, "Inbox").trailing("24"))
                        .item(DrawerItem::new(IconName::Edit, "Drafts"))
                        .item(DrawerItem::new(IconName::Delete, "Trash"))
                        .item(DrawerItem::new(IconName::Settings, "Settings"))
                        .selected(self.drawer_sel)
                        .on_select(move |i, _, cx| {
                            let i = *i;
                            pick.update(cx, |this, cx| {
                                this.drawer_sel = i;
                                cx.notify();
                            })
                        })
                        .on_dismiss(move |_, cx| {
                            close.update(cx, |this, cx| {
                                this.drawer = false;
                                cx.notify();
                            })
                        })
                }
            })
            .child(
                Snackbar::new("Message archived")
                    .open(self.snackbar)
                    .action("Undo", cx.listener(|this, _, _, cx| {
                        this.snackbar = false;
                        cx.notify();
                    }))
                    .on_dismiss(cx.listener(|this, _, _, cx| {
                        this.snackbar = false;
                        cx.notify();
                    })),
            )
            .child({
                let close = |this: &mut Gallery, _: &_, _: &mut Window, cx: &mut Context<Gallery>| {
                    this.dialog = false;
                    cx.notify();
                };
                let dismiss_view = view.clone();
                Dialog::new("Discard draft?")
                    .open(self.dialog)
                    .child("Your unsent message will be permanently deleted.")
                    .action(Button::new("d-cancel", "Cancel").text().on_click(cx.listener(close)))
                    .action(Button::new("d-ok", "Discard").text().on_click(cx.listener(close)))
                    .on_dismiss(move |_, cx| {
                        dismiss_view.update(cx, |this, cx| {
                            this.dialog = false;
                            cx.notify();
                        })
                    })
            })
            .child({
                let close = view.clone();
                let apply = view.clone();
                SideSheet::new("Filters")
                    .open(self.side_sheet)
                    .child("Narrow the results by type, date and owner.")
                    .child(ListItem::new("ss-1", "Only mine").leading_icon(IconName::Person))
                    .child(ListItem::new("ss-2", "Starred").leading_icon(IconName::Favorite))
                    .action(Button::new("ss-apply", "Apply").on_click(move |_, _, cx| {
                        apply.update(cx, |this, cx| {
                            this.side_sheet = false;
                            cx.notify();
                        })
                    }))
                    .on_dismiss(move |_, cx| {
                        close.update(cx, |this, cx| {
                            this.side_sheet = false;
                            cx.notify();
                        })
                    })
            })
    }
}

fn main() {
    Application::new().with_assets(Assets).run(|cx: &mut App| {
        init(cx, 0x6750A4, ThemeMode::Light);
        let bounds = Bounds::centered(None, size(px(980.0), px(820.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| {
                let name = cx.new(|cx| {
                    TextField::new(window, cx)
                        .label("Name")
                        .supporting_text("Filled text field")
                });
                let email = cx.new(|cx| {
                    TextField::new(window, cx)
                        .label("Email")
                        .outlined()
                        .supporting_text("Outlined text field")
                });
                let search = cx.new(|cx| TextField::new(window, cx).search().placeholder("Search"));
                let password = cx.new(|cx| {
                    TextField::new(window, cx)
                        .label("Password")
                        .outlined()
                        .password()
                        .value("hunter2")
                        .supporting_text("Use the eye to show it")
                });
                let with_icons = cx.new(|cx| {
                    TextField::new(window, cx)
                        .label("Find a person")
                        .outlined()
                        .leading_icon(IconName::Person)
                        .trailing_icon(IconName::Close)
                        .supporting_text("Trailing icon clears the field")
                });
                let limited = cx.new(|cx| {
                    TextField::new(window, cx)
                        .label("Username")
                        .max_length(12)
                        .supporting_text("Up to 12 characters")
                });
                let notes = cx.new(|cx| {
                    TextField::new(window, cx)
                        .label("Notes")
                        .outlined()
                        .rows(3)
                        .max_rows(6)
                        .value("A multi-line text area.\nIt wraps long lines and scrolls past six rows.\n\nTry Up / Down, Home / End and Ctrl+Z.")
                        .supporting_text("Enter adds a line, Ctrl+Enter submits")
                });
                let card_field = cx.new(|cx| {
                    TextField::new(window, cx)
                        .label("In a card")
                        .outlined()
                        .placed_on(Surface::ContainerHighest)
                });
                let slider = cx.new(|_| Slider::new().value(0.4));
                let stepped = cx.new(|_| Slider::new().range(0.0, 10.0).step(1.0).value(3.0));
                let dropdown = cx.new(|cx| {
                    Dropdown::new(cx)
                        .label("Fruit")
                        .options(["Apple", "Banana", "Cherry", "Dragon fruit"])
                        .selected(1)
                });
                let dropdown2 = cx.new(|cx| {
                    Dropdown::new(cx).label("Size").outlined().options(["Small", "Medium", "Large"])
                });
                let date = cx.new(DatePicker::new);
                let time = cx.new(|cx| TimePicker::new(cx).time(9, 41));
                // re-render the gallery when these change (to refresh the readouts)
                cx.new(|cx| {
                    cx.observe(&slider, |_, _, cx| cx.notify()).detach();
                    cx.observe(&stepped, |_, _, cx| cx.notify()).detach();
                    cx.observe(&dropdown, |_, _, cx| cx.notify()).detach();
                    cx.observe(&dropdown2, |_, _, cx| cx.notify()).detach();
                    cx.observe(&date, |_, _, cx| cx.notify()).detach();
                    cx.observe(&time, |_, _, cx| cx.notify()).detach();
                    // the trailing icon of the "Find a person" field clears it
                    cx.subscribe(&with_icons, |_, field, event: &TextFieldEvent, cx| {
                        if matches!(event, TextFieldEvent::TrailingClick) {
                            field.update(cx, |f, cx| f.set_text("", cx));
                        }
                    })
                    .detach();
                    Gallery {
                    password,
                    notes,
                    with_icons,
                    limited,
                    variant_idx: 0,
                    card_field,
                    dropdown,
                    dropdown2,
                    date,
                    time,
                    side_sheet: false,
                    appbar_menu: false,
                    menu_closed_at: None,
                    appbar_menu_closed_at: None,
                    card_clicks: 0,
                    banner: true,
                    name,
                    email,
                    radio: 0,
                    dialog: false,
                    menu: false,
                    snackbar: false,
                    snack_gen: 0,
                    search,
                    seg: 1,
                    seg_multi: vec![0],
                    chips: vec!["Rust", "GPUI", "Material"],
                    sheet: false,
                    drawer: false,
                    drawer_sel: 0,
                    list_sel: 0,
                    tab: 0,
                    tab2: 0,
                    nav: 0,
                    slider,
                    stepped,
                    last_action: "-".into(),
                    dark: false,
                    switch_on: true,
                    checked: true,
                    chip_selected: true,
                    clicks: 0,
                    liked: false,
                    toggled: false,
                    }
                })
            },
        )
        .unwrap();
        cx.activate(true);
    });
}

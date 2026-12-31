// SPDX-License-Identifier: GPL-3.0-or-later

//! The dialog for filters and coloring rules.

use std::{cell::RefCell, rc::Rc};

use adw::prelude::*;
use gtk::glib;
use wavewalk_core::{Condition, Field, Filter, Kind, Match, Operand, Operator};

use crate::settings::RuleColor;

/// What the dialog starts with.
pub struct Form {
    pub title: &'static str,
    pub name: String,
    pub filter: Option<Filter>,
    /// Set for coloring rules only.
    pub color: Option<RuleColor>,
    /// Names that are in use by others.
    pub taken: Vec<String>,
}

pub struct Filled {
    pub name: String,
    pub filter: Filter,
    pub color: Option<RuleColor>,
}

/// Tells how many networks match, and how many there are.
type Count = Box<dyn Fn(&Filter) -> (usize, usize)>;

struct Editor {
    name: adw::EntryRow,
    mode: adw::ComboRow,
    color: Option<adw::ComboRow>,
    list: gtk::ListBox,
    lines: RefCell<Vec<Rc<Line>>>,
    result: gtk::Label,
    save: gtk::Button,
    taken: Vec<String>,
    count: Count,
}

/// One condition.
struct Line {
    row: gtk::ListBoxRow,
    field: gtk::DropDown,
    operator: gtk::DropDown,
    /// Holds one of the widgets below, or nothing.
    value: gtk::Stack,
    text: gtk::Entry,
    number: gtk::SpinButton,
    choice: gtk::DropDown,
    remove: gtk::Button,
}

/// Those that can be filtered.
fn fields() -> Vec<Field> {
    let all = Field::ALL.into_iter();
    all.filter(|f| f.kind() != Kind::Time).collect()
}

fn position(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(gtk::INVALID_LIST_POSITION)
}

fn chosen<T: Copy>(list: &gtk::DropDown, values: &[T]) -> Option<T> {
    values.get(usize::try_from(list.selected()).ok()?).copied()
}

impl Line {
    fn new(condition: Option<&Condition>) -> Self {
        let fields = fields();
        let titles: Vec<_> = fields.iter().map(|f| f.title()).collect();
        let field = gtk::DropDown::builder()
            .model(&gtk::StringList::new(&titles))
            .enable_search(true)
            .expression(gtk::PropertyExpression::new(
                gtk::StringObject::static_type(),
                None::<&gtk::Expression>,
                "string",
            ))
            .search_match_mode(gtk::StringFilterMatchMode::Substring)
            .width_request(190)
            .build();
        let operator = gtk::DropDown::builder().width_request(140).build();
        let text = gtk::Entry::builder().hexpand(true).build();
        let number = gtk::SpinButton::with_range(-1000.0, 100_000.0, 1.0);
        number.set_hexpand(true);
        let choice = gtk::DropDown::builder().hexpand(true).build();
        let value = gtk::Stack::builder().hexpand(true).build();
        value.add_named(&text, Some("text"));
        value.add_named(&number, Some("number"));
        value.add_named(&choice, Some("choice"));
        value.add_named(&gtk::Box::default(), Some("nothing"));
        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Remove Condition")
            .css_classes(["flat"])
            .build();
        for (widget, label) in [
            (field.upcast_ref::<gtk::Widget>(), "Field"),
            (operator.upcast_ref(), "Comparison"),
            (text.upcast_ref(), "Value"),
            (number.upcast_ref(), "Value"),
            (choice.upcast_ref(), "Value"),
        ] {
            widget.update_property(&[gtk::accessible::Property::Label(label)]);
        }
        // Screen readers name a drop-down after its value. This tells its purpose.
        field.set_tooltip_text(Some("Field"));
        operator.set_tooltip_text(Some("Comparison"));
        choice.set_tooltip_text(Some("Value"));

        let content = gtk::Box::builder()
            .spacing(6)
            .margin_start(6)
            .margin_end(6)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        content.append(&field);
        content.append(&operator);
        content.append(&value);
        content.append(&remove);
        let row = gtk::ListBoxRow::builder()
            .child(&content)
            .activatable(false)
            .selectable(false)
            .focusable(false)
            .build();
        let line = Self {
            row,
            field,
            operator,
            value,
            text,
            number,
            choice,
            remove,
        };
        if let Some(condition) = condition {
            line.show(condition);
        } else {
            line.field_chosen();
        }
        line
    }

    fn show(&self, condition: &Condition) {
        let field = condition.field();
        if let Some(index) = fields().iter().position(|f| *f == field) {
            self.field.set_selected(position(index));
        }
        self.field_chosen();
        let operators = Operator::for_kind(field.kind());
        if let Some(index) = operators.iter().position(|o| *o == condition.operator()) {
            self.operator.set_selected(position(index));
        }
        match condition.operand() {
            Some(Operand::Text(text)) => {
                self.text.set_text(text);
                let same = |choice: &String| choice.eq_ignore_ascii_case(text);
                if let Some(index) = field.choices().iter().position(same) {
                    self.choice.set_selected(position(index));
                }
            }
            Some(Operand::Number(number)) => {
                // Values written by hand can have decimals.
                if number.fract() != 0.0 {
                    self.number.set_digits(2);
                }
                self.number.set_value(*number);
            }
            Some(Operand::Flag(flag)) => self.choice.set_selected(u32::from(!flag)),
            None => {}
        }
        self.operator_chosen();
    }

    fn field(&self) -> Option<Field> {
        chosen(&self.field, &fields())
    }

    fn operator(&self) -> Option<Operator> {
        chosen(&self.operator, Operator::for_kind(self.field()?.kind()))
    }

    /// Offers what fits the field.
    fn field_chosen(&self) {
        let Some(field) = self.field() else { return };
        let before = self.operator.selected_item();
        let names: Vec<_> = Operator::for_kind(field.kind())
            .iter()
            .map(|o| o.name())
            .collect();
        let choices = match field.kind() {
            Kind::Flag => vec!["Yes".to_owned(), "No".to_owned()],
            _ => field.choices(),
        };
        let choices: Vec<_> = choices.iter().map(String::as_str).collect();
        self.choice.set_model(Some(&gtk::StringList::new(&choices)));
        self.operator.set_model(Some(&gtk::StringList::new(&names)));
        // The same comparison as before, if it exists.
        let before = before.and_downcast::<gtk::StringObject>();
        let same = before.and_then(|b| names.iter().position(|n| *n == b.string()));
        self.operator.set_selected(position(same.unwrap_or(0)));
        self.operator_chosen();
    }

    fn operator_chosen(&self) {
        let page = match (self.field().map(Field::kind), self.operator()) {
            (Some(kind), Some(operator)) if operator.needs_operand() => match kind {
                Kind::Text => "text",
                Kind::Number => "number",
                Kind::Choice | Kind::Flag => "choice",
                Kind::Time => "nothing",
            },
            _ => "nothing",
        };
        self.value.set_visible_child_name(page);
        let unit = self.field().and_then(Field::unit).unwrap_or_default();
        self.number
            .set_tooltip_text(Some(unit).filter(|u| !u.is_empty()));
    }

    /// `None` if a value is missing.
    fn condition(&self) -> Option<Condition> {
        let (field, operator) = (self.field()?, self.operator()?);
        let operand = if operator.needs_operand() {
            Some(match field.kind() {
                Kind::Text => Operand::Text(self.text.text().trim().to_owned()),
                Kind::Number => Operand::Number(self.number.value()),
                Kind::Flag => Operand::Flag(self.choice.selected() == 0),
                Kind::Choice | Kind::Time => {
                    let index = usize::try_from(self.choice.selected()).ok()?;
                    Operand::Text(field.choices().get(index)?.clone())
                }
            })
        } else {
            None
        };
        Condition::new(field, operator, operand)
    }
}

impl Editor {
    fn mode(&self) -> Match {
        match self.mode.selected() {
            0 => Match::All,
            _ => Match::Any,
        }
    }

    fn filter(&self) -> Option<Filter> {
        let lines = self.lines.borrow();
        let conditions: Option<Vec<_>> = lines
            .iter()
            .map(|line| line.condition().map(Filter::Condition))
            .collect();
        Some(Filter::Group {
            mode: self.mode(),
            conditions: conditions.filter(|c| !c.is_empty())?,
        })
    }

    fn filled(&self) -> Option<Filled> {
        let name = self.name.text().trim().to_owned();
        if name.is_empty() || self.taken.contains(&name) {
            return None;
        }
        let color = self.color.as_ref().and_then(|list| {
            let index = usize::try_from(list.selected()).ok()?;
            RuleColor::ALL.get(index).copied()
        });
        Some(Filled {
            name,
            filter: self.filter()?,
            color,
        })
    }

    /// Tells what the filter does, or what is missing.
    fn refresh(&self) {
        let is_taken = self
            .taken
            .iter()
            .any(|taken| taken == self.name.text().trim());
        let text = match self.filter() {
            _ if is_taken => "This name is already in use.".to_owned(),
            Some(filter) => {
                let (matching, all) = (self.count)(&filter);
                format!("Matches {matching} of {all} networks")
            }
            None => "Enter a value for each condition.".to_owned(),
        };
        self.result.set_text(&text);
        self.save.set_sensitive(self.filled().is_some());
        // At least one condition must stay.
        let lines = self.lines.borrow();
        for line in lines.iter() {
            line.remove.set_sensitive(lines.len() > 1);
        }
    }

    fn add(self: &Rc<Self>, condition: Option<&Condition>) -> Rc<Line> {
        let line = Rc::new(Line::new(condition));
        self.list.append(&line.row);
        self.lines.borrow_mut().push(line.clone());

        // The editor owns the line, so the line must not own the editor.
        let on = |then: fn(&Rc<Editor>, &Rc<Line>)| {
            let (editor, line) = (Rc::downgrade(self), Rc::downgrade(&line));
            move || {
                if let (Some(editor), Some(line)) = (editor.upgrade(), line.upgrade()) {
                    then(&editor, &line);
                }
            }
        };
        let changed = on(|editor, line| {
            line.field_chosen();
            editor.refresh();
        });
        line.field.connect_selected_notify(move |_| changed());
        let changed = on(|editor, line| {
            line.operator_chosen();
            editor.refresh();
        });
        line.operator.connect_selected_notify(move |_| changed());
        let changed = on(|editor, _| editor.refresh());
        line.text.connect_changed(move |_| changed());
        let changed = on(|editor, _| editor.refresh());
        line.number.connect_value_changed(move |_| changed());
        let changed = on(|editor, _| editor.refresh());
        line.choice.connect_selected_notify(move |_| changed());
        let remove = on(|editor, line| {
            editor.list.remove(&line.row);
            editor.lines.borrow_mut().retain(|l| !Rc::ptr_eq(l, line));
            editor.refresh();
        });
        line.remove.connect_clicked(move |_| remove());
        line
    }
}

/// Opens the dialog. `save` is called once, unless the user cancels.
pub fn show(
    parent: &impl IsA<gtk::Widget>,
    form: Form,
    count: impl Fn(&Filter) -> (usize, usize) + 'static,
    save: impl Fn(Filled) + 'static,
) {
    let name = adw::EntryRow::builder()
        .title("Name")
        .text(&form.name)
        .build();
    let general = adw::PreferencesGroup::new();
    general.add(&name);
    let color = form.color.map(|color| {
        let names = RuleColor::ALL.map(RuleColor::name);
        let list = adw::ComboRow::builder()
            .title("Color")
            .model(&gtk::StringList::new(&names))
            .build();
        let index = RuleColor::ALL.iter().position(|c| *c == color);
        list.set_selected(position(index.unwrap_or(0)));
        general.add(&list);
        list
    });
    let mode = adw::ComboRow::builder()
        .title("Networks Must Match")
        .model(&gtk::StringList::new(&["All conditions", "Any condition"]))
        .build();
    general.add(&mode);

    let add = gtk::Button::builder()
        .child(
            &adw::ButtonContent::builder()
                .icon_name("list-add-symbolic")
                .label("Add Condition")
                .build(),
        )
        .css_classes(["flat"])
        .build();
    let conditions = adw::PreferencesGroup::builder()
        .title("Conditions")
        .header_suffix(&add)
        .build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    conditions.add(&list);
    let result = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .margin_top(12)
        .css_classes(["dim-label"])
        .build();
    conditions.add(&result);

    let page = adw::PreferencesPage::new();
    page.add(&general);
    page.add(&conditions);
    let cancel = gtk::Button::with_label("Cancel");
    let save_button = gtk::Button::builder()
        .label("Save")
        .css_classes(["suggested-action"])
        .build();
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    header.pack_start(&cancel);
    header.pack_end(&save_button);
    let view = adw::ToolbarView::builder().content(&page).build();
    view.add_top_bar(&header);
    let dialog = adw::Dialog::builder()
        .title(form.title)
        .child(&view)
        .content_width(680)
        .content_height(520)
        .build();

    let editor = Rc::new(Editor {
        name,
        mode,
        color,
        list,
        lines: RefCell::default(),
        result,
        save: save_button,
        taken: form.taken,
        count: Box::new(count),
    });
    match form.filter.as_ref().and_then(Filter::as_list) {
        Some((mode, conditions)) if !conditions.is_empty() => {
            editor.mode.set_selected(u32::from(mode == Match::Any));
            for condition in conditions {
                editor.add(Some(condition));
            }
        }
        _ => {
            editor.add(None);
        }
    }
    editor.refresh();

    let refresh = {
        let weak = Rc::downgrade(&editor);
        move || {
            if let Some(editor) = weak.upgrade() {
                editor.refresh();
            }
        }
    };
    editor.name.connect_changed({
        let refresh = refresh.clone();
        move |_| refresh()
    });
    editor.mode.connect_selected_notify(move |_| refresh());
    let weak = Rc::downgrade(&editor);
    add.connect_clicked(move |_| {
        if let Some(editor) = weak.upgrade() {
            let line = editor.add(None);
            editor.refresh();
            line.field.grab_focus();
        }
    });
    cancel.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));
    let weak = Rc::downgrade(&editor);
    editor.save.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            if let Some(filled) = weak.upgrade().and_then(|e| e.filled()) {
                dialog.close();
                save(filled);
            }
        }
    ));
    let name = editor.name.clone();
    // The dialog keeps the editor alive. Everything else refers to it weakly.
    dialog.connect_closed(move |_| {
        let _ = &editor;
    });
    dialog.present(Some(parent));
    name.grab_focus();
}

// SPDX-License-Identifier: GPL-3.0-or-later

//! What the views with tables and cards share: lists that change in place.

use std::{cell::RefCell, rc::Rc};

use gtk::{gio, glib::BoxedAnyObject, prelude::*};

/// Items of one type in a [`gio::ListStore`], with the cells that show them.
pub struct Items<T> {
    pub store: gio::ListStore,
    bound: Bound<T>,
}

/// Puts an item into the widgets of a cell.
type Render<T> = Rc<dyn Fn(&gtk::Widget, &T)>;

/// The cells that show something at the moment. GTK creates only a limited
/// number.
type Bound<T> = Rc<RefCell<Vec<(gtk::ListItem, Render<T>)>>>;

impl<T: PartialEq + 'static> Items<T> {
    pub fn new() -> Self {
        Self {
            store: gio::ListStore::new::<BoxedAnyObject>(),
            bound: Rc::default(),
        }
    }

    /// `create` makes the widgets for one cell, without any content, and
    /// `render` fills them. A table has one factory per column.
    pub fn factory(
        &self,
        create: impl Fn() -> gtk::Widget + 'static,
        render: impl Fn(&gtk::Widget, &T) + 'static,
    ) -> gtk::SignalListItemFactory {
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(move |_, cell| {
            if let Some(cell) = cell.downcast_ref::<gtk::ListItem>() {
                cell.set_child(Some(&create()));
            }
        });
        let (bound, render) = (self.bound.clone(), Rc::new(render) as Render<T>);
        factory.connect_bind(move |_, cell| {
            if let Some(cell) = cell.downcast_ref::<gtk::ListItem>() {
                show(cell, &*render);
                bound.borrow_mut().push((cell.clone(), render.clone()));
            }
        });
        let bound = self.bound.clone();
        factory.connect_unbind(move |_, cell| {
            bound.borrow_mut().retain(|(known, _)| known != cell);
        });
        factory
    }

    /// Shows these items. Those with the same key as before stay where they
    /// are, so that nothing jumps while somebody reads.
    pub fn set<K: PartialEq>(&self, new: Vec<T>, key: impl Fn(&T) -> K) {
        let known: Vec<K> = self
            .objects()
            .iter()
            .map(|object| key(&object.borrow::<T>()))
            .collect();
        let keys: Vec<K> = new.iter().map(key).collect();
        let same =
            |pairs: &mut dyn Iterator<Item = (&K, &K)>| pairs.take_while(|(a, b)| a == b).count();
        let start = same(&mut known.iter().zip(&keys));
        let rest = known.len().min(keys.len()) - start;
        let end = same(&mut known.iter().rev().zip(keys.iter().rev()).take(rest));

        let mut added = Vec::new();
        for (position, item) in new.into_iter().enumerate() {
            let old = if position < start {
                Some(position)
            } else if position >= keys.len() - end {
                Some(position + known.len() - keys.len())
            } else {
                None
            };
            let old = old
                .and_then(|p| self.store.item(u32::try_from(p).ok()?))
                .and_downcast::<BoxedAnyObject>();
            match old {
                Some(object) => {
                    object.replace(item);
                }
                None => added.push(BoxedAnyObject::new(item)),
            }
        }
        let removed = known.len() - start - end;
        if removed > 0 || !added.is_empty() {
            let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
            self.store.splice(count(start), count(removed), &added);
        }
        for (cell, render) in self.bound.borrow().iter() {
            show(cell, &**render);
        }
    }

    fn objects(&self) -> Vec<BoxedAnyObject> {
        let objects = self.store.iter::<BoxedAnyObject>();
        objects.flatten().collect()
    }
}

fn show<T: 'static>(cell: &gtk::ListItem, render: &dyn Fn(&gtk::Widget, &T)) {
    if let Some(item) = cell.item().and_downcast::<BoxedAnyObject>()
        && let Some(child) = cell.child()
        && let Ok(item) = item.try_borrow::<T>()
    {
        render(&child, &item);
    }
}

/// A text of several lines that can hold names from strangers.
pub fn text(classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .use_markup(false)
        .css_classes(classes.to_vec())
        .build()
}

/// Sets only what differs, because GTK redraws what is set.
pub fn set_text(label: &gtk::Label, text: &str) {
    if label.text() != text {
        label.set_text(text);
    }
    label.set_visible(!text.is_empty());
}

/// All widgets in a box, from the first to the last.
pub fn children(widget: &gtk::Widget) -> impl Iterator<Item = gtk::Widget> {
    let mut next = widget.first_child();
    std::iter::from_fn(move || {
        let current = next.take()?;
        next = current.next_sibling();
        Some(current)
    })
}

/// The labels in a box.
pub fn labels(widget: &gtk::Widget) -> Vec<gtk::Label> {
    children(widget)
        .filter_map(|child| child.downcast().ok())
        .collect()
}

/// The line above a view, with its title.
pub fn title_line(title: &gtk::Label, note: &gtk::Label) -> gtk::Box {
    let line = gtk::Box::builder()
        .spacing(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    line.append(title);
    line.append(note);
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lists need no display, so this runs everywhere.
    #[test]
    fn known_items_stay() {
        let items = Items::<(u8, &str)>::new();
        let set = |new: &[(u8, &'static str)]| items.set(new.to_vec(), |item| item.0);
        let content = || -> Vec<(u8, &str)> {
            let objects = items.objects();
            objects.iter().map(|o| *o.borrow::<(u8, &str)>()).collect()
        };
        for new in [
            &[(1, "a"), (2, "b"), (3, "c")][..],
            &[(1, "a"), (3, "d")],
            &[(1, "a"), (2, "e"), (4, "f"), (3, "g")],
            &[(5, "h"), (3, "g")],
            &[(3, "g"), (3, "g")],
            &[],
            &[(3, "i")],
        ] {
            set(new);
            assert_eq!(content(), new);
        }

        set(&[(1, "a"), (2, "b"), (3, "c")]);
        let before = items.objects();
        let changes = Rc::new(RefCell::new(Vec::new()));
        items.store.connect_items_changed({
            let changes = changes.clone();
            move |_, position, removed, added| changes.borrow_mut().push((position, removed, added))
        });
        set(&[(1, "x"), (2, "y"), (3, "z")]);
        assert_eq!(items.objects(), before);
        assert!(changes.borrow().is_empty(), "only the content changed");
        set(&[(1, "x"), (3, "z")]);
        assert_eq!(*changes.borrow(), [(1, 1, 0)]);
    }
}

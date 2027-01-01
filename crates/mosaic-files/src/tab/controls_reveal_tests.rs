use super::*;

#[test]
fn reveal_replaces_the_selection_once_without_a_display() {
    // These are GObjects and data models, not widgets. No window or GTK display is needed.
    let rows = gio::ListStore::new::<glib::Object>();
    for _ in 0..5_000 {
        rows.append(&glib::Object::new::<glib::Object>());
    }
    let selection: gtk::MultiSelection = glib::Object::builder().property("model", &rows).build();
    selection.select_item(4_999, true);
    let notifications = Rc::new(Cell::new(0));
    let visits = Rc::new(Cell::new(0));
    let (observed, sizes) = (notifications.clone(), visits.clone());
    selection.connect_selection_changed(move |model, _, _| {
        observed.set(observed.get() + 1);
        sizes.set(sizes.get() + model.selection().size());
    });
    let desired = selection.selection().copy();
    desired.remove_all();
    assert_eq!(replace_reveal_selection(&selection, &desired), None);
    assert!(selection.is_selected(4_999));
    assert_eq!(notifications.get(), 0);
    // Sorted/filtered visible model positions, deliberately sparse, omitting prior selection.
    for i in 0..2_000 {
        desired.add(1 + i * 2);
    }
    assert_eq!(replace_reveal_selection(&selection, &desired), Some(1));
    assert!((0..5_000).all(|p| selection.is_selected(p) == (p < 4_000 && p % 2 == 1)));
    assert_eq!(notifications.get(), 1);
    assert_eq!(visits.get(), 2_000);
    assert_eq!(replace_reveal_selection(&selection, &desired), Some(1));
    assert_eq!(
        notifications.get(),
        1,
        "unchanged selection should not be published again"
    );
}

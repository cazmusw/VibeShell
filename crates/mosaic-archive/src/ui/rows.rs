use super::data::Item;
use gtk::{gio, glib, prelude::*};
use std::sync::Arc;
mod imp {
    use super::*;
    use gtk::gio::subclass::prelude::*;
    use std::cell::RefCell;
    #[derive(Default)]
    pub struct Rows {
        pub data: RefCell<Vec<Arc<Item>>>,
        pub cache: RefCell<std::collections::HashMap<u32, glib::WeakRef<glib::Object>>>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Rows {
        const NAME: &'static str = "MosaicArchiveRows";
        type Type = super::Rows;
        type Interfaces = (gio::ListModel,);
    }
    impl ObjectImpl for Rows {}
    impl ListModelImpl for Rows {
        fn item_type(&self) -> glib::Type {
            glib::BoxedAnyObject::static_type()
        }
        fn n_items(&self) -> u32 {
            self.data.borrow().len().min(u32::MAX as usize) as u32
        }
        fn item(&self, p: u32) -> Option<glib::Object> {
            if let Some(o) = self.cache.borrow().get(&p).and_then(|x| x.upgrade()) {
                return Some(o);
            }
            let row = self.data.borrow().get(p as usize)?.clone();
            let o: glib::Object = glib::BoxedAnyObject::new(row).upcast();
            let mut cache = self.cache.borrow_mut();
            if cache.len() > 2048 && cache.len().is_multiple_of(1024) {
                cache.retain(|_, r| r.upgrade().is_some());
            }
            cache.insert(p, o.downgrade());
            Some(o)
        }
    }
}
glib::wrapper! {pub struct Rows(ObjectSubclass<imp::Rows>) @implements gio::ListModel;}
impl Rows {
    pub fn new() -> Self {
        glib::Object::new()
    }
    pub fn replace(&self, v: Vec<Arc<Item>>) {
        use gtk::glib::subclass::prelude::*;
        let old = self.n_items();
        self.imp().cache.borrow_mut().clear();
        self.imp().data.replace(v);
        self.items_changed(0, old, self.n_items());
    }
}
pub fn row(o: &glib::Object) -> Arc<Item> {
    o.downcast_ref::<glib::BoxedAnyObject>()
        .expect("archive row")
        .borrow::<Arc<Item>>()
        .clone()
}

//! A history entry is a reading position, not merely a route name.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Place {
    pub route: String,
    pub query: String,
    pub top: f64,
}
#[derive(Default)]
pub(super) struct History {
    back: Vec<Place>,
    next: Vec<Place>,
}
impl History {
    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }
    pub fn can_forward(&self) -> bool {
        !self.next.is_empty()
    }
    pub fn push(&mut self, place: Place) {
        self.next.clear();
        if self.back.last() != Some(&place) {
            self.back.push(place);
        }
        if self.back.len() > 64 {
            self.back.remove(0);
        }
    }
    pub fn back(&mut self, current: Place) -> Option<Place> {
        let last = self.back.pop()?;
        self.next.push(current);
        Some(last)
    }
    pub fn forward(&mut self, current: Place) -> Option<Place> {
        let next = self.next.pop()?;
        self.back.push(current);
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(route: &str, query: &str, top: f64) -> Place {
        Place {
            route: route.into(),
            query: query.into(),
            top,
        }
    }
    #[test]
    fn search_result_back_and_forward_restore_exact_positions() {
        let mut h = History::default();
        let search = at("theme", "цвет", 183.5);
        let result = at("dock", "", 704.0);
        h.push(search.clone());
        assert_eq!(h.back(result.clone()), Some(search.clone()));
        assert_eq!(h.forward(search), Some(result));
    }
    #[test]
    fn revisiting_after_back_discards_future_and_bounds_memory() {
        let mut h = History::default();
        for n in 0..100 {
            h.push(at("dock", &n.to_string(), n as f64));
        }
        assert_eq!(h.back.len(), 64);
        let p = h.back(at("theme", "", 0.)).unwrap();
        h.push(p);
        assert!(h.forward(at("theme", "", 0.)).is_none());
    }
}

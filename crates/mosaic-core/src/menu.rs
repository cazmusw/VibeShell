pub type RowWire = (
    i32,
    i32,
    String,
    bool,
    bool,
    String,
    String,
    i32,
    String,
    bool,
);
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct MenuRow {
    pub id: i32,
    pub parent: i32,
    pub label: String,
    pub enabled: bool,
    pub visible: bool,
    pub kind: String,
    pub toggle_type: String,
    pub toggle_state: i32,
    pub icon_name: String,
    pub submenu: bool,
}
impl MenuRow {
    pub fn wire(&self) -> RowWire {
        (
            self.id,
            self.parent,
            self.label.clone(),
            self.enabled,
            self.visible,
            self.kind.clone(),
            self.toggle_type.clone(),
            self.toggle_state,
            self.icon_name.clone(),
            self.submenu,
        )
    }
    pub fn from_wire(w: RowWire) -> Self {
        Self {
            id: w.0,
            parent: w.1,
            label: w.2,
            enabled: w.3,
            visible: w.4,
            kind: w.5,
            toggle_type: w.6,
            toggle_state: w.7,
            icon_name: w.8,
            submenu: w.9,
        }
    }
}
#[derive(Clone, Debug, serde::Serialize)]
pub struct MenuSnapshot {
    pub token: u64,
    pub revision: u32,
    pub rows: Vec<MenuRow>,
}
impl MenuSnapshot {
    pub fn can_click(&self, token: u64, id: i32) -> bool {
        self.token == token
            && id != 0
            && self
                .rows
                .iter()
                .any(|r| r.id == id && r.enabled && r.visible && r.kind == "standard" && !r.submenu)
    }
}

use wayland_client;

mod interfaces {
    use wayland_client::backend as wayland_backend;

    wayland_scanner::generate_interfaces!("protocol/mosaic-toplevel-control-v1.xml");
}

use interfaces::*;

wayland_scanner::generate_client_code!("protocol/mosaic-toplevel-control-v1.xml");

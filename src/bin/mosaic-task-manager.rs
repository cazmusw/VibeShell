#[path = "mosaic_task_manager/dashboard.rs"]
mod dashboard;
#[path = "mosaic_task_manager/menu.rs"]
mod menu;
#[path = "mosaic_task_manager/metrics.rs"]
mod metrics;
#[path = "mosaic_task_manager/proc_stat.rs"]
mod proc_stat;
#[path = "mosaic_task_manager/processes.rs"]
mod processes;

#[path = "mosaic_task_manager/actions.rs"]
mod actions;
#[path = "mosaic_task_manager/app.rs"]
mod app;
#[path = "mosaic_task_manager/sampling.rs"]
mod sampling;
#[path = "mosaic_task_manager/table.rs"]
mod table;
#[path = "mosaic_task_manager/window.rs"]
mod window;

fn main() -> gtk::glib::ExitCode {
    app::run()
}

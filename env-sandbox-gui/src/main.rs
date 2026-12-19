use env_sandbox_gui::gui::{App, Options, Page};
use env_sandbox_gui::models::Store;

const USAGE: &str = "EnvSandbox GUI\n\nUSAGE: env-sandbox-gui [--page launch|presets|logs|settings|about] [--run] [--size WxH]\n\n  --page   open on this page\n  --size   initial window size, e.g. 1180x800\n  --run    execute the default form once at start-up (real execution)\n";

fn main() -> eframe::Result {
    let mut opts = Options::default();
    let mut size = (1180.0_f32, 800.0_f32);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--page" => match args.next().as_deref().and_then(Page::parse) {
                Some(p) => opts.page = Some(p),
                None => {
                    eprintln!("{USAGE}");
                    std::process::exit(2);
                }
            },
            "--run" => opts.autorun = true,
            "--size" => match args.next().as_deref().and_then(|s| s.split_once('x')).and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))) {
                Some(sz) => size = sz,
                None => {
                    eprintln!("{USAGE}");
                    std::process::exit(2);
                }
            },
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(());
            }
            other => {
                eprintln!("unknown argument {other:?}\n\n{USAGE}");
                std::process::exit(2);
            }
        }
    }
    let native = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("EnvSandbox")
            .with_inner_size([size.0, size.1])
            .with_min_inner_size([760.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native("EnvSandbox", native, Box::new(move |_cc| Ok(Box::new(App::new(Store::default_location(), opts.clone())))))
}

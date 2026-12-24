//! Lists the files. Given read access only.
#![cfg_attr(target_os = "none", no_std, no_main)]
use nebula_user::ui::{self, Screen, Ui};
use nebula_user::*;

struct Files(usize);

impl Screen for Files {
    fn title(&self) -> &'static [u8] {
        b"FILES"
    }

    fn draw(&mut self, ui: &mut Ui) {
        let mut name = [0u8; NAME_MAX];
        let rows = (ui.body().h - 40) / 30;
        for i in 0..rows {
            let n = list(self.0, i, &mut name);
            if n < 0 {
                break;
            }
            ui.line(i, ui::WHITE, &name[..n as usize]);
        }
    }
}

fn main(count: usize) -> usize {
    let Some([display, fs]) = ui::grants(count) else {
        return 2;
    };
    // Least privilege is checked, not assumed.
    if open(fs, "home/probe", OPEN_CREATE | OPEN_WRITE) != E_PERM {
        println!("files: FAIL could write with a read-only handle");
        return 4;
    }
    let Some(mut screen) = Ui::open(display) else {
        return 3;
    };
    ui::run(&mut screen, &mut Files(fs), false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}

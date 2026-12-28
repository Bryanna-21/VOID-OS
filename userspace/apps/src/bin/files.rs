//! Lists the files. Given read access only.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::edit;
use libos::touch::Phase;
use libos::ui::{self, Screen, Text, Ui};
use libos::*;

struct Files {
    fs: usize,
    /// Index of the file on the first row.
    first: usize,
    /// Where a drag began, and the first row then.
    drag: Option<(usize, usize)>,
}

/// Height of a row, as `Ui::line` draws them.
const ROW: usize = 30;

fn rows(ui: &Ui) -> usize {
    (ui.body().h - 70) / ROW
}

impl Files {
    fn count(&self) -> usize {
        let mut name = [0u8; NAME_MAX];
        let mut n = 0;
        while list(self.fs, n, &mut name) >= 0 {
            n += 1;
        }
        n
    }
}

impl Screen for Files {
    fn title(&self) -> &'static [u8] {
        b"FILES"
    }

    fn draw(&mut self, ui: &mut Ui) {
        let total = self.count();
        let rows = rows(ui);
        self.first = self.first.min(total.saturating_sub(rows));
        let mut name = [0u8; NAME_MAX];
        for i in 0..rows {
            let n = list(self.fs, self.first + i, &mut name);
            if n < 0 {
                break;
            }
            ui.line(i, ui::WHITE, &name[..n as usize]);
        }
        if total > rows {
            let shown = Text::of(format_args!(
                "{}-{} OF {total}  DRAG TO SCROLL",
                self.first + 1,
                self.first + rows
            ));
            ui.line(rows, ui::GREY, shown.get());
        }
    }

    fn drag(&mut self, ui: &mut Ui, phase: Phase, _x: usize, y: usize) {
        if phase == Phase::Down {
            self.drag = Some((y, self.first));
            return;
        }
        let Some((from, first)) = self.drag else {
            return;
        };
        let next = edit::scrolled(first, from, y, ROW, self.count(), rows(ui));
        if next != self.first {
            self.first = next;
            ui.repaint(self);
        }
        if phase == Phase::Up {
            println!("files: showing from {}", self.first + 1);
            self.drag = None;
        }
    }
}

fn main(count: usize) -> usize {
    let Some([display, fs]) = grants(count) else {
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
    let mut files = Files {
        fs,
        first: 0,
        drag: None,
    };
    ui::run(&mut screen, &mut files, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}

//! Which models suit this computer?

use std::path::{Path, PathBuf};

/// What matters about a computer. Nothing here leaves it.
#[derive(Clone, Debug, PartialEq)]
pub struct Computer {
    /// How many things it can do at once.
    pub hands: usize,
    /// Memory, in bytes.
    pub memory: u64,
    /// It can count in eights (AVX2 or NEON), which the networks rely on.
    pub quick: bool,
    /// It has a battery, so it's a laptop or a tablet.
    pub battery: bool,
}

/// How much the models may ask of the computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Too little memory for any model. The rest of Yaad works.
    Off,
    /// One part of the processor, and the smallest models.
    Light,
    Standard,
    /// A larger model for search.
    Best,
}

const GB: u64 = 1 << 30;

impl Computer {
    /// This computer.
    pub fn here() -> Computer {
        Computer::read(Path::new("/"))
    }

    fn read(root: &Path) -> Computer {
        let text = |p: &str| std::fs::read_to_string(root.join(p)).unwrap_or_default();
        // A container or a service can have less than the whole computer.
        let own = text("sys/fs/cgroup/memory.max").trim().parse().unwrap_or(u64::MAX);
        let all = text("proc/meminfo")
            .lines()
            .find_map(|l| l.strip_prefix("MemTotal:")?.trim().strip_suffix("kB")?.trim().parse::<u64>().ok())
            .map_or(0, |kb| kb * 1024);
        let power = std::fs::read_dir(root.join("sys/class/power_supply")).into_iter().flatten().flatten();
        let is = |f: &Path, name: &str, what: &str| std::fs::read_to_string(f.join(name)).is_ok_and(|t| t.trim() == what);
        Computer {
            hands: std::thread::available_parallelism().map_or(1, |n| n.get()),
            memory: all.min(own),
            quick: quick(),
            // A mouse or a phone can have a battery too: those say "Device".
            battery: power.map(|f| f.path()).any(|f| is(&f, "type", "Battery") && !is(&f, "scope", "Device")),
        }
    }
}

#[cfg(target_arch = "x86_64")]
fn quick() -> bool {
    std::arch::is_x86_feature_detected!("avx2")
}

#[cfg(not(target_arch = "x86_64"))]
fn quick() -> bool {
    cfg!(target_arch = "aarch64")
}

impl Level {
    pub fn of(c: &Computer) -> Level {
        // The system keeps a little for itself: 8 GB is 7.6 or so.
        match c.memory {
            m if m < 2 * GB => Level::Off,
            m if m <= 8 * GB || c.hands < 4 || !c.quick => Level::Light,
            m if m >= 15 * GB && c.hands >= 8 && !c.battery => Level::Best,
            _ => Level::Standard,
        }
    }

    /// How many threads a network may use.
    pub fn threads(self, c: &Computer) -> usize {
        match self {
            Level::Off | Level::Light => 1,
            Level::Standard => (c.hands / 2).clamp(1, 2),
            // One is always left for the rest of the computer.
            Level::Best => c.hands.saturating_sub(1).clamp(1, 4),
        }
    }
}

/// How warm the processor is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heat {
    /// In °C.
    pub now: f64,
    /// Heavy work should stop here. It's well before the processor slows
    /// itself down, because a person hears the fan earlier.
    pub hot: f64,
}

impl Heat {
    /// None if the computer doesn't say, as in a virtual machine.
    pub fn here() -> Option<Heat> {
        Heat::read(Path::new("/sys/class"))
    }

    /// `paused` is what it was before: it has to cool down by some degrees
    /// first, or the work would start and stop all the time.
    pub fn pause(self, paused: bool) -> bool {
        self.now >= if paused { self.hot - 10.0 } else { self.hot }
    }

    fn read(class: &Path) -> Option<Heat> {
        let text = |p: PathBuf| std::fs::read_to_string(p).unwrap_or_default().trim().to_owned();
        // In thousandths. Some sensors say 0 or nonsense.
        let degrees = |p: PathBuf| text(p).parse::<f64>().ok().map(|t| t / 1000.0).filter(|t| (1.0..=150.0).contains(t));
        let inside = |p: &str| std::fs::read_dir(class.join(p)).into_iter().flatten().flatten().map(|f| f.path());
        let mut found = Vec::new();
        for chip in inside("hwmon") {
            let name = text(chip.join("name"));
            if ["coretemp", "k10temp", "zenpower", "cpu_thermal"].contains(&&*name) {
                let at = |n: u32, what: &str| degrees(chip.join(format!("temp{n}_{what}")));
                found.extend((1..=64).filter_map(|n| Some((at(n, "input")?, at(n, "crit")))));
            }
        }
        if found.is_empty() {
            for zone in inside("thermal") {
                let kind = text(zone.join("type")).to_lowercase();
                if kind == "x86_pkg_temp" || kind.contains("cpu") || kind.contains("soc") {
                    found.extend(degrees(zone.join("temp")).map(|t| (t, None)));
                }
            }
        }
        let hot = |crit: Option<f64>| crit.map_or(85.0, |c| (c - 15.0).clamp(60.0, 85.0));
        let all = found.into_iter().map(|(now, crit)| Heat { now, hot: hot(crit) });
        all.max_by(|a, b| (a.now - a.hot).total_cmp(&(b.now - b.hot)))
    }
}

/// Is the charger in? A computer without a battery is always plugged in.
pub fn plugged_in() -> bool {
    charger(Path::new("/sys/class/power_supply"))
}

fn charger(supplies: &Path) -> bool {
    let mut empties = false;
    for supply in std::fs::read_dir(supplies).into_iter().flatten().flatten() {
        let says = |f: &str| std::fs::read_to_string(supply.path().join(f)).unwrap_or_default().trim().to_owned();
        match says("type").as_str() {
            "Mains" | "USB" if says("online") == "1" => return true,
            // A mouse has a battery too.
            "Battery" if says("scope") != "Device" => empties |= says("status") == "Discharging",
            _ => {}
        }
    }
    !empties
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feels_the_heat() {
        let d = std::env::temp_dir().join(format!("yaad-heat-{}", std::process::id()));
        let put = |f: &str, t: &str| {
            let f = d.join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, t).unwrap();
        };
        assert_eq!(Heat::read(&d), None);
        put("thermal/thermal_zone0/type", "acpitz\n");
        put("thermal/thermal_zone0/temp", "99000\n");
        assert_eq!(Heat::read(&d), None, "that isn't the processor");
        put("thermal/thermal_zone1/type", "x86_pkg_temp\n");
        put("thermal/thermal_zone1/temp", "61000\n");
        assert_eq!(Heat::read(&d), Some(Heat { now: 61.0, hot: 85.0 }));
        put("hwmon/hwmon0/name", "nvme\n");
        put("hwmon/hwmon0/temp1_input", "90000\n");
        put("hwmon/hwmon1/name", "coretemp\n");
        put("hwmon/hwmon1/temp1_input", "0\n");
        put("hwmon/hwmon1/temp2_input", "70000\n");
        put("hwmon/hwmon1/temp3_input", "72000\n");
        put("hwmon/hwmon1/temp3_crit", "90000\n");
        assert_eq!(Heat::read(&d), Some(Heat { now: 72.0, hot: 75.0 }));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn knows_if_the_charger_is_in() {
        let d = std::env::temp_dir().join(format!("yaad-charger-{}", std::process::id()));
        let put = |f: &str, t: &str| {
            let f = d.join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, t).unwrap();
        };
        assert!(charger(&d), "no battery");
        put("mouse/type", "Battery\n");
        put("mouse/scope", "Device\n");
        put("mouse/status", "Discharging\n");
        assert!(charger(&d), "only the mouse has one");
        put("BAT0/type", "Battery\n");
        put("BAT0/status", "Discharging\n");
        assert!(!charger(&d));
        put("AC/type", "Mains\n");
        put("AC/online", "0\n");
        assert!(!charger(&d));
        put("AC/online", "1\n");
        assert!(charger(&d));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn cools_down_before_it_goes_on() {
        let at = |now| Heat { now, hot: 85.0 };
        assert!(!at(84.0).pause(false) && at(85.0).pause(false));
        assert!(at(76.0).pause(true) && !at(74.0).pause(true));
    }

    fn computer(gb: u64, hands: usize) -> Computer {
        Computer { hands, memory: gb * GB - GB / 3, quick: true, battery: false }
    }

    #[test]
    fn suits_the_computer() {
        for (c, level) in [
            (computer(1, 4), Level::Off),
            (computer(4, 4), Level::Light),
            (computer(8, 16), Level::Light),
            (computer(16, 2), Level::Light),
            (computer(12, 8), Level::Standard),
            (computer(16, 4), Level::Standard),
            (computer(16, 8), Level::Best),
            (Computer { battery: true, ..computer(32, 16) }, Level::Standard),
            (Computer { quick: false, ..computer(32, 16) }, Level::Light),
        ] {
            assert_eq!(Level::of(&c), level, "{c:?}");
        }
    }

    #[test]
    fn leaves_room_for_other_programs() {
        for hands in 1..40 {
            let c = computer(32, hands);
            let [light, standard, best] = [Level::Light, Level::Standard, Level::Best].map(|l| l.threads(&c));
            assert!(1 == light && light <= standard && standard <= best && best < hands.max(2));
            // Yaad doesn't take more than half without being asked.
            assert!(Level::of(&c).threads(&c) <= (hands / 2).max(1));
        }
    }

    #[test]
    fn reads_the_computer() {
        let d = std::env::temp_dir().join(format!("yaad-choose-{}", std::process::id()));
        let put = |f: &str, t: &str| {
            let f = d.join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, t).unwrap();
        };
        put("proc/meminfo", "MemTotal:       16000000 kB\nMemFree:  1 kB\n");
        put("sys/class/power_supply/mouse/type", "Battery\n");
        put("sys/class/power_supply/mouse/scope", "Device\n");
        put("sys/class/power_supply/AC/type", "Mains\n");
        let c = Computer::read(&d);
        assert_eq!((c.memory, c.battery), (16_384_000_000, false));
        put("sys/fs/cgroup/memory.max", "4000000000\n");
        put("sys/class/power_supply/BAT0/type", "Battery\n");
        let c = Computer::read(&d);
        assert_eq!((c.memory, c.battery), (4_000_000_000, true));
        put("sys/fs/cgroup/memory.max", "max\n");
        assert_eq!(Computer::read(&d).memory, 16_384_000_000);
        std::fs::remove_dir_all(d).unwrap();
    }
}

//! Which models suit this computer?

use std::path::Path;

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

#[cfg(test)]
mod tests {
    use super::*;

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

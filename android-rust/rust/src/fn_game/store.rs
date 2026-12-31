use super::engine::tr;

pub const BLADE_POINTS: [u32; 7] = [0, 500, 150, 300, 800, 1200, 650];
pub const BLADE_ORDER: [usize; 7] = [0, 2, 3, 1, 6, 4, 5];
pub const NIGHT_POINTS: u32 = 400;

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Options {
    pub english: bool,
    pub sound: bool,
    pub blitz: bool,
    pub free_bombs: bool,
    pub soft: bool,
    pub night: bool,
    pub blade: usize,
    /// Classic, Zen, Arcade, Free
    pub best: [u32; 4],
    /// лучший счёт за всё время — по нему открываются клинки
    pub peak: u32,
}

impl Options {
    pub fn owns(&self, blade: usize) -> bool { self.peak >= BLADE_POINTS[blade] }
    pub fn night_unlocked(&self) -> bool { self.peak >= NIGHT_POINTS }

    pub fn unlock(&mut self, score: u32) -> Option<String> {
        if score <= self.peak { return None; }
        let old = self.peak;
        self.peak = score;
        let mut names: Vec<&str> = BLADE_ORDER.iter().filter(|&&b| old < BLADE_POINTS[b] && score >= BLADE_POINTS[b])
            .map(|&b| blade_name(b)).collect();
        if old < NIGHT_POINTS && score >= NIGHT_POINTS { names.push(tr("Ночная доска", "Night board")); }
        (!names.is_empty()).then(|| format!("{}: {}", tr("Открыто", "Unlocked"), names.join(" · ")))
    }

    pub fn encode(&self) -> String {
        let b = |v: bool| v as u32;
        format!("{} {} {} {} {} {} {} {} {} {} {} {}", b(self.english), b(self.sound), b(self.blitz), b(self.free_bombs),
            b(self.soft), b(self.night), self.blade, self.best[0], self.best[1], self.best[2], self.best[3], self.peak)
    }

    pub fn decode(s: &str) -> Self {
        let v: Vec<u32> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        let mut o = Options { sound: true, blitz: true, ..Default::default() };
        if v.len() != 12 { return o; }
        o.english = v[0] != 0;
        o.sound = v[1] != 0;
        o.blitz = v[2] != 0;
        o.free_bombs = v[3] != 0;
        o.soft = v[4] != 0;
        o.night = v[5] != 0;
        o.best = [v[7], v[8], v[9], v[10]];
        o.peak = v[11].max(*o.best.iter().max().unwrap());
        o.blade = if (v[6] as usize) < 7 && o.owns(v[6] as usize) { v[6] as usize } else { 0 };
        o.night &= o.night_unlocked();
        o
    }
}

pub fn blade_name(b: usize) -> &'static str {
    [tr("Классическая сталь", "Classic Steel"), tr("Плазменный луч", "Plasma Edge"), tr("Сакура", "Cherry Blossom"),
     tr("Неоновый лёд", "Neon Ice"), tr("Огненный дракон", "Fire Dragon"), tr("Тень ниндзя", "Shadow Blade"),
     tr("Золотой клинок", "Golden Blade")][b]
}
pub fn blade_skill(b: usize) -> &'static str {
    [tr("Зона разреза +8%", "+8% slice radius"), tr("+2 за комбо из 4", "+2 on combos of 4"),
     tr("Щит от бомбы раз в 30 с", "Bomb shield every 30 s"), tr("Заморозка · 3 с из 20", "Freeze · 3 s every 20 s"),
     tr("Ожог · +1 за 4 фрукта", "Burn · +1 per 4 fruit"), tr("Бомбы вдвое реже", "Half as many bombs"),
     tr("Крит +10 · шанс 10%", "10% chance of +10 crit")][b]
}


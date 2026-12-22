//! Réglages, enregistrés dans %APPDATA%\Folio\config.txt.
use crate::fs::Sort;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Icons,
    List,
    Columns,
    Gallery,
}
pub const VIEWS: [View; 4] = [View::Icons, View::List, View::Columns, View::Gallery];

#[derive(Clone)]
pub struct Config {
    pub view: View,
    pub icon: f32,
    pub sort: Sort,
    pub desc: bool,
    pub hidden: bool,
    pub ext: bool,
    /// 0 : automatique, 1 : clair, 2 : sombre.
    pub theme: u8,
    pub side_w: f32,
    pub side: bool,
    pub win: (i32, i32, i32, i32, bool),
    pub favs: Vec<String>,
    pub asked: bool,
    /// Ctrl K ouvre Spotlight depuis n'importe quelle application.
    pub spot: bool,
}
impl Default for Config {
    fn default() -> Self {
        Config {
            view: View::Icons,
            icon: 68.0,
            sort: Sort::Name,
            desc: false,
            hidden: false,
            ext: true,
            theme: 0,
            side_w: 208.0,
            side: true,
            win: (0, 0, 0, 0, false),
            favs: vec![],
            asked: false,
            spot: true,
        }
    }
}
fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Folio").join("config.txt"))
}
impl Config {
    pub fn load() -> Config {
        let mut c = Config::default();
        let Some(s) = file().and_then(|f| std::fs::read_to_string(f).ok()) else { return c };
        for l in s.lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            let n: f32 = v.parse().unwrap_or(0.0);
            match k {
                "vue" => c.view = VIEWS[(n as usize).min(3)],
                "icones" => c.icon = n.clamp(32.0, 192.0),
                "tri" => c.sort = [Sort::Name, Sort::Date, Sort::Size, Sort::Kind][(n as usize).min(3)],
                "inverse" => c.desc = n > 0.0,
                "caches" => c.hidden = n > 0.0,
                "extensions" => c.ext = n > 0.0,
                "theme" => c.theme = (n as u8).min(2),
                "barre" => c.side_w = n.clamp(160.0, 360.0),
                "barre_visible" => c.side = n > 0.0,
                "spotlight" => c.spot = n > 0.0,
                "accueil" => c.asked = n > 0.0,
                "favori" => c.favs.push(v.into()),
                "fenetre" => {
                    let p: Vec<i32> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                    if p.len() == 5 {
                        c.win = (p[0], p[1], p[2], p[3], p[4] != 0)
                    }
                }
                _ => {}
            }
        }
        c
    }
    pub fn save(&self) {
        let Some(f) = file() else { return };
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let mut s = format!(
            "vue={}\nicones={}\ntri={}\ninverse={}\ncaches={}\nextensions={}\ntheme={}\nbarre={}\nbarre_visible={}\naccueil={}\nspotlight={}\nfenetre={},{},{},{},{}\n",
            self.view as u8, self.icon, self.sort as u8, self.desc as u8, self.hidden as u8, self.ext as u8, self.theme, self.side_w, self.side as u8, self.asked as u8, self.spot as u8, self.win.0, self.win.1, self.win.2, self.win.3, self.win.4 as u8
        );
        for v in &self.favs {
            s += &format!("favori={v}\n");
        }
        // Écriture atomique : jamais de réglages tronqués.
        let t = f.with_extension("tmp");
        if std::fs::write(&t, s).is_ok() {
            let _ = std::fs::rename(&t, &f);
        }
    }
}

//! Settings → a console → Logo: an official logo from the list on Wikimedia Commons, or a picture of your own, put in
//! `themes/<console>/` for the shelf's tabs.

use rustyshelf_core::logofind;

use super::*;

impl Settings {
    pub(super) fn logo_page(&self, id: &str) -> Page {
        let name = systems().console(id).map_or(id.to_string(), |c| c.name.clone());
        let mut rows = Vec::new();
        for (at, (label, licence)) in logofind::offered(id).into_iter().enumerate() {
            let cid = id.to_string();
            rows.push(Row {
                label: label.into(),
                value: licence.into(),
                hint: "Downloads it from Wikimedia Commons and puts it on the console's tab.".into(),
                press: Some(Box::new(move |s: &mut Settings| s.fetch_logo(&cid, at))),
                step: None,
            });
        }
        let own_id = id.to_string();
        rows.push(Row {
            label: "A picture of your own".into(),
            hint: "A PNG, SVG, WebP or JPEG logo, copied into themes\\<console>\\ beside RustyShelf.".into(),
            press: Some(Box::new(move |s: &mut Settings| s.pick(Pick::Logo(own_id.clone()), "Choose a logo", false))),
            ..Row::default()
        });
        if logofind::logo_file(&self.app_root, id).is_some() {
            let gone = id.to_string();
            rows.push(Row {
                label: "Remove the logo".into(),
                hint: "The tab shows the console's band again.".into(),
                press: Some(Box::new(move |s: &mut Settings| {
                    logofind::remove(&s.app_root, &gone);
                    s.logo_changed("The logo is gone".into());
                })),
                ..Row::default()
            });
        }
        let lead = if logofind::offered(id).is_empty() {
            format!("{name}'s logo on its tab along the top, when Settings → Shelf → Tab look is Your logos. There's no logo on the list for {name}: choose a picture of your own.")
        } else {
            format!("{name}'s logo on its tab along the top, when Settings → Shelf → Tab look is Your logos. The ones listed are Public domain or CC0 on Wikimedia Commons, downloaded only when you choose one.")
        };
        Page { title: "Logo".into(), lead, rows }
    }

    fn fetch_logo(&mut self, id: &str, at: usize) {
        if self.logo_got.is_some() {
            return;
        }
        let (id, data, root) = (id.to_string(), paths::data_dir(&self.app_root), self.app_root.clone());
        self.say("Getting the logo…".into());
        self.logo_got = Some(Later::spawn(move || {
            let f = logofind::fetch(&data, &id, at)?;
            logofind::set(&root, &id, &f).map(|_| "The logo is on the tab".to_string()).map_err(|e| format!("Couldn't keep the logo: {e}"))
        }));
    }

    /// Every console with a tab and no logo yet gets the first logo Wikimedia Commons has for it, one after another.
    /// A logo of your own, or one chosen, is left as it is.
    pub(super) fn fetch_all_logos(&mut self) {
        if self.logo_got.is_some() {
            return;
        }
        let ids: Vec<String> = self.tab_shelves.iter().map(|t| t.0.clone()).filter(|id| logofind::logo_file(&self.app_root, id).is_none() && !logofind::offered(id).is_empty()).collect();
        if ids.is_empty() {
            self.say("Every console Wikimedia Commons has a logo for has one.".into());
            return;
        }
        let (data, root) = (paths::data_dir(&self.app_root), self.app_root.clone());
        self.say(format!("Getting {} logo{}…", ids.len(), plural_s(ids.len())));
        self.logo_got = Some(Later::spawn(move || {
            let (mut got, mut last) = (0, String::new());
            for id in &ids {
                match logofind::fetch(&data, id, 0).and_then(|f| logofind::set(&root, id, &f).map_err(|e| e.to_string())) {
                    Ok(_) => got += 1,
                    Err(why) => last = why,
                }
            }
            if got == 0 {
                Err(last)
            } else {
                Ok(format!("{got} logo{} on the tabs", if got == 1 { " is" } else { "s are" }))
            }
        }));
    }

    pub(super) fn set_logo_file(&mut self, id: &str, file: &Path) {
        let said = match logofind::set(&self.app_root, id, file) {
            Ok(_) => "Your logo is on the tab".to_string(),
            Err(e) => format!("Couldn't keep the logo: {e}"),
        };
        self.logo_changed(said);
    }

    fn logo_changed(&mut self, said: String) {
        self.logo_gen = self.logo_gen.wrapping_add(1);
        if self.tab_look() != "logo" {
            self.say(format!("{said}. Settings → Shelf → Tab look → Your logos shows it."));
        } else {
            self.say(said);
        }
        self.redraw = true;
    }

    /// The download asked for, once it's done.
    pub(super) fn poll_logo(&mut self) {
        let Some(got) = self.logo_got.as_ref().and_then(Later::poll) else { return };
        self.logo_got = None;
        match got {
            Ok(said) => self.logo_changed(said),
            Err(why) => self.say(why),
        }
        self.redraw = true;
    }

    /// Bumped when a console's logo changes, so the tabs read them again.
    pub fn logo_gen(&self) -> u32 {
        self.logo_gen
    }
}

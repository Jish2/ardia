use super::*;

pub(super) struct Both {
    files: Files,
    model: Model,
}

fn sorted<T: Ord>(mut items: Vec<T>) -> Vec<T> {
    items.sort();
    items
}

fn in_order(tried: Option<Try>) -> Option<(String, Vec<String>)> {
    tried.map(|one| (one.stamp, sorted(one.known)))
}

impl Both {
    pub(super) fn new() -> Both {
        let (folder, dir) = data_dir();
        Both {
            files: Files(folder, dir, SignOut::default()),
            model: Model::default(),
        }
    }

    fn agree(&self) {
        let (files, model) = (&self.files, &self.model);
        assert_eq!(files.unfinished_starts(), model.unfinished);
        assert_eq!(
            version_in(&files.1.root().join(KEPT_COUNT)),
            model.before_the_sign_out
        );
        assert_eq!(files.session(), model.session);
        assert_eq!(sorted(files.aside()), sorted(model.aside()));
        assert_eq!(
            sorted(set_aside_sessions(&files.1)),
            sorted(model.aside.clone())
        );
        assert_eq!(in_order(tried(&files.1)), in_order(model.tried.clone()));
    }

    fn on_both<T: PartialEq + std::fmt::Debug>(
        &mut self,
        on_files: impl FnOnce(&mut Files) -> T,
        on_model: impl FnOnce(&mut Model) -> T,
    ) -> T {
        let answer = on_files(&mut self.files);
        assert_eq!(answer, on_model(&mut self.model));
        self.agree();
        answer
    }
}

impl Disk for Both {
    fn unfinished_starts(&self) -> u32 {
        self.files.unfinished_starts()
    }

    fn guard_counts(&mut self, unfinished: u32) {
        self.on_both(
            |files| files.guard_counts(unfinished),
            |model| model.guard_counts(unfinished),
        );
    }

    fn sign_out_asked(&mut self) {
        self.on_both(Files::sign_out_asked, Model::sign_out_asked);
    }

    fn sign_out_cancelled(&mut self) {
        self.on_both(Files::sign_out_cancelled, Model::sign_out_cancelled);
    }

    fn set_aside(&mut self, folder: SetAside) -> bool {
        let same = folder.clone();
        self.on_both(
            |files| files.set_aside(folder),
            |model| model.set_aside(same),
        )
    }

    fn prepare(&mut self, note: GuardNote, session_fits: bool) -> bool {
        self.on_both(
            |files| files.prepare(note, session_fits),
            |model| model.prepare(note, session_fits),
        )
    }

    fn session(&self) -> Option<u32> {
        self.files.session()
    }

    fn save(&mut self, version: u32) {
        self.on_both(|files| files.save(version), |model| model.save(version));
    }

    fn aside(&self) -> Vec<(String, u32)> {
        self.files.aside()
    }

    fn settle(&mut self) {
        self.on_both(Files::settle, Model::settle);
    }

    fn remembers_a_try(&self) -> bool {
        self.files.remembers_a_try()
    }
}

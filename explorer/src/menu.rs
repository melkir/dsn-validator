//! The commands, and the menu bar of macOS. Other systems have none outside the window.
use cpui::Keymap;

#[cfg(target_os = "macos")]
pub use mac::Bar;
#[cfg(not(target_os = "macos"))]
pub use other::Bar;

cpui::actions! {
    pub enum Command {
        Open = "open",
        Search = "search",
        List = "list",
        Norm = "norm",
        Close = "close",
        Save = "save",
        SaveAs = "save-as",
        Undo = "undo",
        Redo = "redo",
        Add = "add",
        Delete = "delete",
        Fix = "fix",
        Quit = "quit",
    }
}

/// An item of the menu bar: what it does, its name, and the keys that also do it.
#[cfg_attr(not(target_os = "macos"), expect(dead_code, reason = "only macOS has the menu bar"))]
enum Entry {
    Do(Command, &'static str, &'static str),
    /// What the system does with the window.
    System(&'static std::ffi::CStr, &'static str, &'static str),
    Line,
    /// Another menu, with what follows.
    Menu(&'static str),
}

use Entry::{Do, Line, Menu, System};

/// The system gives the first menu the name of the program. It would quit without asking about the
/// changes that are not saved, so that is a command.
const ENTRIES: [Entry; 32] = [
    Menu(""),
    System(c"orderFrontStandardAboutPanel:", "À propos", ""),
    Line,
    System(c"hide:", "Masquer", "mod-h"),
    System(c"hideOtherApplications:", "Masquer les autres", "mod-alt-h"),
    System(c"unhideAllApplications:", "Tout afficher", ""),
    Line,
    Do(Command::Quit, "Quitter", "mod-q"),
    Menu("Fichier"),
    Do(Command::Open, "Ouvrir…", "mod-o"),
    Line,
    Do(Command::Close, "Fermer", "mod-w"),
    Do(Command::Save, "Enregistrer", "mod-s"),
    Do(Command::SaveAs, "Enregistrer sous…", "mod-shift-s"),
    Menu("Édition"),
    Do(Command::Undo, "Annuler", "mod-z"),
    Do(Command::Redo, "Rétablir", "mod-shift-z"),
    Line,
    Do(Command::Add, "Ajouter une rubrique ou un bloc…", "mod-i"),
    Do(Command::Delete, "Supprimer", DELETE),
    Line,
    Do(Command::Fix, "Appliquer les corrections automatiques", ""),
    Line,
    Do(Command::Search, "Rechercher…", "mod-f"),
    Menu("Présentation"),
    Do(Command::List, "Afficher ou masquer la liste", "mod-b"),
    Do(Command::Norm, "Afficher ou masquer la norme", "mod-shift-b"),
    Line,
    System(c"toggleFullScreen:", "Activer ou quitter le plein écran", "mod-ctrl-f"),
    Menu("Fenêtre"),
    System(c"performMiniaturize:", "Placer dans le Dock", "mod-m"),
    System(c"performZoom:", "Réduire/agrandir", ""),
];

/// The key that deletes, as menus write it. It is left to the table, as it also deletes text.
const DELETE: &str = "\u{8}";

/// The keys that the window listens to.
pub fn keymap() -> Keymap {
    ENTRIES.iter().fold(Keymap::new(), |keys, entry| match entry {
        Do(command, _, key) if key.starts_with("mod-") => keys.bind(key, *command),
        Do(..) | System(..) | Line | Menu(_) => keys,
    })
}

#[cfg(not(target_os = "macos"))]
mod other {
    use super::Command;
    use cpui::Waker;

    /// The commands chosen: none.
    pub struct Bar(Vec<Command>);

    impl Bar {
        pub fn new(_: Waker) -> Self {
            Self(Vec::new())
        }

        pub fn sync(&self, _: Vec<Command>) -> Vec<Command> {
            self.0.clone()
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{Command, DELETE, ENTRIES, Entry};
    use cpui::{Action, Waker};
    use objc2::{
        DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
        rc::Retained,
        runtime::{NSObject, NSObjectProtocol, Sel},
        sel,
    };
    use objc2_app_kit::{
        NSApplication, NSEvent, NSEventModifierFlags as Flags, NSMenu, NSMenuItem,
    };
    use objc2_foundation::NSString;
    use std::cell::RefCell;

    /// The keys of an item, as the system writes them.
    fn keys(keys: &str) -> (&str, Flags) {
        keys.split('-').fold(("", Flags::empty()), |(last, flags), part| match part {
            "mod" => (last, flags | Flags::Command),
            "shift" => (last, flags | Flags::Shift),
            "ctrl" => (last, flags | Flags::Control),
            "alt" => (last, flags | Flags::Option),
            key => (key, flags),
        })
    }

    /// What the items and the window tell each other.
    struct Choices {
        made: RefCell<Vec<Command>>,
        possible: RefCell<Vec<Command>>,
        waker: Waker,
    }

    define_class!(
        // SAFETY: NSObject asks nothing of its subclasses, and this one has no `Drop`.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = Choices]
        struct Target;

        // SAFETY: the protocol asks nothing more.
        unsafe impl NSObjectProtocol for Target {}

        impl Target {
            // SAFETY: the signature is that of an action.
            #[unsafe(method(choose:))]
            fn choose(&self, item: &NSMenuItem) {
                self.ivars().made.borrow_mut().extend(command(item));
                self.ivars().waker.wake();
            }

            /// The system asks it before it shows an item.
            // SAFETY: the signature is that of the method of NSMenuItemValidation.
            #[unsafe(method(validateMenuItem:))]
            fn validate(&self, item: &NSMenuItem) -> bool {
                command(item).is_some_and(|c| self.ivars().possible.borrow().contains(&c))
            }
        }
    );

    /// The tag of an item is the position of its command.
    fn command(item: &NSMenuItem) -> Option<Command> {
        Command::all().get(usize::try_from(item.tag()).ok()?).copied()
    }

    define_class!(
        // SAFETY: NSMenu may be subclassed, and this one has no `Drop`.
        #[unsafe(super(NSMenu))]
        #[thread_kind = MainThreadOnly]
        struct Main;

        impl Main {
            /// The menus show the keys of the commands but leave them to the window, where the
            /// box being typed in comes first.
            // SAFETY: the signature is that of the method of NSMenu.
            #[unsafe(method(performKeyEquivalent:))]
            fn take(&self, event: &NSEvent) -> bool {
                // SAFETY: the same method of the superclass.
                !ours(event) && unsafe { msg_send![super(self), performKeyEquivalent: event] }
            }
        }
    );

    /// Whether the keys pressed are those of a command that the window makes.
    fn ours(event: &NSEvent) -> bool {
        let Some(pressed) = event.charactersIgnoringModifiers() else { return false };
        // The key that deletes has another character in menus.
        let pressed = pressed.to_string().to_lowercase().replace('\u{7f}', DELETE);
        let every = Flags::Command | Flags::Shift | Flags::Control | Flags::Option;
        let pressed = (&*pressed, event.modifierFlags() & every);
        ENTRIES.iter().any(|entry| matches!(entry, Entry::Do(.., key) if keys(key) == pressed))
    }

    /// Nothing outside the main thread, as in tests. The items do not keep their target alive.
    pub struct Bar(Option<Retained<Target>>);

    impl Bar {
        pub fn new(waker: Waker) -> Self {
            Self(MainThreadMarker::new().map(|main| build(main, waker)))
        }

        /// The commands chosen since the last call. The others are grayed out from now on.
        pub fn sync(&self, possible: Vec<Command>) -> Vec<Command> {
            self.0.as_ref().map_or(Vec::new(), |target| {
                target.ivars().possible.replace(possible);
                target.ivars().made.take()
            })
        }
    }

    fn build(main: MainThreadMarker, waker: Waker) -> Retained<Target> {
        let (made, possible) = (RefCell::default(), RefCell::default());
        let target = Target::alloc(main).set_ivars(Choices { made, possible, waker });
        // SAFETY: the signature of `init` is that of NSObject.
        let target: Retained<Target> = unsafe { msg_send![super(target), init] };
        // SAFETY: the signature of `init` is that of NSMenu.
        let bar: Retained<Main> = unsafe { msg_send![Main::alloc(main), init] };
        let mut menu = NSMenu::new(main);
        for entry in &ENTRIES {
            let item = match entry {
                Entry::Line => NSMenuItem::separatorItem(main),
                Entry::Menu(title) => {
                    menu = NSMenu::initWithTitle(NSMenu::alloc(main), &NSString::from_str(title));
                    let item = NSMenuItem::new(main);
                    item.setSubmenu(Some(&menu));
                    bar.addItem(&item);
                    continue;
                }
                Entry::Do(command, name, key) => {
                    let item = named(main, name, key, sel!(choose:));
                    let tag = Command::all().iter().position(|other| other == command);
                    item.setTag(tag.and_then(|tag| isize::try_from(tag).ok()).unwrap_or(-1));
                    // SAFETY: the target has this action, and lives as long as the program.
                    unsafe { item.setTarget(Some(&target)) };
                    item
                }
                Entry::System(action, name, key) => named(main, name, key, Sel::register(action)),
            };
            menu.addItem(&item);
        }
        NSApplication::sharedApplication(main).setMainMenu(Some(&bar));
        target
    }

    fn named(main: MainThreadMarker, name: &str, key: &str, action: Sel) -> Retained<NSMenuItem> {
        let (item, (key, flags)) = (NSMenuItem::new(main), keys(key));
        item.setTitle(&NSString::from_str(name));
        item.setKeyEquivalent(&NSString::from_str(key));
        item.setKeyEquivalentModifierMask(flags);
        // SAFETY: these actions take any sender.
        unsafe { item.setAction(Some(action)) };
        item
    }
}

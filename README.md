# LIBCOSMIC

## Household validation

The complete required fork suite is implemented in
`.github/workflows/household.yml`; its workspace lockfiles are described in
[HOUSEHOLD.md](HOUSEHOLD.md). Run the CI commands locally as follows (weston must be installed):

```sh
APP_FEATURES=about,autosize,multi-window,tokio,winit,surface-message,wayland,wgpu,dbus-config
cargo test --locked --lib
cargo check --locked --lib --no-default-features --features "$APP_FEATURES"
cargo test --locked --no-default-features --features about,autosize,multi-window,tokio,winit,surface-message,wgpu,wayland --lib lifecycle_tests -- --test-threads=1
cargo test --locked --no-default-features --features about,autosize,multi-window,tokio,winit,surface-message,wgpu,wayland --lib popup_state_tests -- --test-threads=1
cargo test --locked --no-default-features --features winit,wayland,tokio,multi-window --test exit_teardown
cargo test --locked -p cosmic-theme
(cd iced && cargo test --locked -p iced_core --lib)
(cd iced && cargo test --locked -p iced_widget --lib)
(cd iced && cargo test --locked -p iced_wgpu --lib failure_tests)
(cd iced && cargo test --locked -p iced_tiny_skia --lib failure_tests)
(cd iced && cargo test --locked -p iced_tiny_skia --features svg,image --lib)
(cd winit && cargo check -p winit-wayland)
```

This toolkit has no standalone Flatpak package; consuming applications validate
their finished Flatpak builds when adopting a new fork revision.


A platform toolkit based on iced for creating applets and applications for the COSMIC™ desktop.

## Documentation

- [API Documentation](https://pop-os.github.io/libcosmic/cosmic/): Automatically generated from this repository via `cargo doc`
- [libcosmic Book](https://pop-os.github.io/libcosmic-book/): A reference for learning libcosmic

## Templates

- https://github.com/pop-os/cosmic-app-template: Application project template
- https://github.com/pop-os/cosmic-applet-template: Panel applet project template

## Dependencies

While libcosmic is written entirely in Rust, some of its dependencies may require shared system library headers to be installed. On Pop!_OS, the following dependencies are all that's necessary to compile a typical COSMIC project:

```sh
sudo apt install cargo cmake just libexpat1-dev libfontconfig-dev libfreetype-dev libxkbcommon-dev pkgconf
```

## Made-for-COSMIC Flatpak IDs

To identify a project as a COSMIC Application, add `<id>com.system76.CosmicApplication</id>` to the provides section of the project's metainfo.

```xml
<provides>
  <id>com.system76.CosmicApplication</id>
</provides>
```

For COSMIC Applets, use `com.system76.CosmicApplet`.

```xml
<provides>
  <id>com.system76.CosmicApplet</id>
</provides>
```

## Publishing

> Before submission, ensure that the app or applet is not violating section 5 of the [COSMIC trademark policy](https://github.com/pop-os/cosmic-epoch/blob/master/TRADEMARK.md).

Applets must be submitted to the official [COSMIC Flatpak](https://github.com/pop-os/cosmic-flatpak/) repository. This repository can be added to the system through the COSMIC Store if it is not already installed by the OS.

Applications may be submitted to [Flathub](https://docs.flathub.org/docs/for-app-authors/submission). Desktop-specific components—such as COSMIC applets—are not permitted on Flathub so make sure to submit them to the COSMIC Flatpak repository instead.

## Examples

Some examples are included in the [examples](./examples) directory to to kickstart your
COSMIC adventure. To run them, you need to clone the repository with the following commands:

```sh
git clone --recurse-submodules https://github.com/pop-os/libcosmic
cd libcosmic
```

If you have already cloned the repository, run these to sync with the latest updates:

```sh
git fetch origin
git checkout master
git reset --hard origin/master
```

The examples may then be run by their cargo project names, such as `just run application`.

## Cargo Features

Available cargo features to choose from:

- `a11y`: Experimental accessibility support.
- `animated-image`: Enables animated images from the image crate.
- `debug`: Enables addtional debugging features.
- `smol`: Uses smol as the preferred async runtime.
  - Conflicts with `tokio`
- `tokio`: Uses tokio as the preferred async runtime.
  - If unset, the default executor defined by iced will be used.
  - Conflicts with `smol`
- `wayland`: Wayland-compatible client windows.
  - Conflicts with `winit`
- `winit`: Cross-platform and X11 client window support
  - Conflicts with `wayland`
- `wgpu`: GPU accelerated rendering with WGPU.
  - By default, softbuffer is used for software rendering.
- `xdg-portal`: Enables XDG portal dialog integrations.

### Project Showcase

- [COSMIC App Library](https://github.com/pop-os/cosmic-applibrary)
- [COSMIC Applets](https://github.com/pop-os/cosmic-applets)
- [COSMIC Launcher](https://github.com/pop-os/cosmic-launcher)
- [COSMIC Notifications](https://github.com/pop-os/cosmic-notifications)
- [COSMIC Panel](https://github.com/pop-os/cosmic-panel)
- [COSMIC Text Editor](https://github.com/pop-os/cosmic-text-editor)
- [COSMIC Settings](https://github.com/pop-os/cosmic-settings)

## Licence

Licensed under the [Mozilla Public License 2.0](https://choosealicense.com/licenses/mpl-2.0).

## Contact

- [Mattermost](https://chat.pop-os.org/)
- [Lemmy](https://lemmy.world/c/pop_os)
- [Mastodon](https://fosstodon.org/@pop_os_official)
- [Reddit](https://www.reddit.com/r/pop_os/)
- [Twitter](https://twitter.com/pop_os_official)
- [Instagram](https://www.instagram.com/pop_os_official)


## Household native text menus

The fork's native input, editor, selectable text and plain selectable `Text`
implement `widget::text_context_menu::TextMenuTarget`. A wrapper can take native
menu requests and execute typed actions while supplying its own presentation.
Stock menus use the same executor. Input paste preserves native control-character
filtering and `on_paste` precedence; editor edits emit `on_action` immediately,
leaving the application responsible for `Content::perform`.

`TextMenuSession` owns a source's presentation and generation-checked mailbox.
Capture `text_context_menu::current_window_id()` when constructing a wrapper,
keep one session in its retained tree, and call `open` with resolved
`TextMenuView` roots. Keep custom messages alongside the returned generation;
`take_choice` returns that generation with `Edit(TextAction)` or `Custom(index)`.
Take choices before forwarding source events, then call `dismiss_on_event`.
Use `overlay` for the fallback presentation; native popups use the existing
runtime pipeline. Dropping the session cancels its surface and rejects late
choices. The owner is not cloneable; input drag snapshots get a fresh session.


Focused regressions reuse the headless tiny-skia selection fixtures:

```sh
cargo test --locked --no-default-features --features about,autosize,multi-window,tokio,winit,surface-message,wgpu,wayland --lib selection_tests -- --test-threads=1
cargo test --locked --no-default-features --features about,autosize,multi-window,tokio,winit,surface-message,wgpu,wayland --lib lifecycle_tests -- --test-threads=1
cargo test --locked --no-default-features --features about,autosize,multi-window,tokio,winit,surface-message,wgpu,wayland --lib popup_state_tests -- --test-threads=1
```

The complete required fork suite is documented in [HOUSEHOLD.md](HOUSEHOLD.md)
and implemented in `.github/workflows/household.yml`. This toolkit has no
standalone Flatpak package; consuming applications validate their finished
Flatpak builds when adopting a new fork revision.

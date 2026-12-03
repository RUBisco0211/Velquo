//! Explicit static SVGs: unlike the default `Assets`, this also contains our
//! application icons. `icon_assets!` embeds bytes in debug builds as well, so
//! the .app does not rely on files in the developer's Cargo registry.
gpui_kit::assets::icon_assets!(
    VelquoAssets,
    [
        ALargeSmall,
        ArrowDown,
        ArrowLeft,
        ArrowRight,
        ArrowUp,
        Asterisk,
        Ban,
        BatteryCharging,
        BatteryFull,
        BatteryLow,
        BatteryMedium,
        BatteryWarning,
        Battery,
        Bell,
        BookOpen,
        Bot,
        Building2,
        Calendar,
        CaseSensitive,
        ChartPie,
        Check,
        ChevronDown,
        ChevronLeft,
        ChevronRight,
        ChevronUp,
        ChevronsUpDown,
        CircleAlert,
        CircleCheck,
        CircleUser,
        CircleX,
        Close,
        Copy,
        Cpu,
        Dash,
        Delete,
        EllipsisVertical,
        Ellipsis,
        ExternalLink,
        EyeOff,
        Eye,
        FileText,
        File,
        FolderClosed,
        FolderOpen,
        Folder,
        Frame,
        GalleryVerticalEnd,
        Github,
        Globe,
        HardDrive,
        HeartOff,
        Heart,
        Inbox,
        Info,
        Inspector,
        LayoutDashboard,
        LoaderCircle,
        Loader,
        Map,
        Maximize,
        MemoryStick,
        Menu,
        Mic,
        Minimize,
        Minus,
        Moon,
        Network,
        Palette,
        PanelBottomOpen,
        PanelBottom,
        PanelLeftClose,
        PanelLeftOpen,
        PanelLeft,
        PanelRightClose,
        PanelRightOpen,
        PanelRight,
        Pause,
        Play,
        Plus,
        Redo2,
        Redo,
        RefreshCw,
        Replace,
        ResizeCorner,
        RotateCw,
        Search,
        Settings2,
        Settings,
        SortAscending,
        SortDescending,
        SquareTerminal,
        Square,
        StarFill,
        StarOff,
        Star,
        Sun,
        ThumbsDown,
        ThumbsUp,
        TriangleAlert,
        Undo2,
        Undo,
        User,
        WindowClose,
        WindowMaximize,
        WindowMinimize,
        WindowRestore,
        BellRing,
        Download,
        Keyboard,
        Laptop,
        Link,
        Lock,
        Monitor,
        PanelsTopLeft,
        Power,
        Send,
        Signal,
        SkipBack,
        SkipForward,
        Smartphone,
        Tablet,
        Terminal,
        Trash,
        Unlink,
        Upload,
        VolumeX,
        Wifi,
        X,
    ]
);

pub(crate) fn source() -> impl gpui_kit::AssetSource {
    VelquoAssets
}

/// Runs without a window or daemon, including from a copied application bundle.
pub(crate) fn validate() -> anyhow::Result<usize> {
    use gpui_kit::AssetSource;
    let assets = source();
    let paths = assets.list("icons/")?;
    anyhow::ensure!(!paths.is_empty(), "No embedded icons");
    let renderer = gpui_kit::SvgRenderer::new(std::sync::Arc::new(source()));
    for path in &paths {
        let bytes = assets
            .load(path)?
            .ok_or_else(|| anyhow::anyhow!("Missing asset {path}"))?;
        let image = renderer.render_single_frame(&bytes, 1.)?;
        anyhow::ensure!(
            image.as_bytes(0).is_some_and(|bytes| bytes
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] > 0)),
            "Icon {path} renders completely transparent"
        );
    }
    Ok(paths.len())
}

#[cfg(test)]
mod tests {
    use gpui_kit::{assets::IconName, AssetSource};

    #[test]
    fn every_application_icon_loads_from_the_runtime_source() {
        let assets = super::source();
        let renderer = gpui_kit::SvgRenderer::new(std::sync::Arc::new(super::source()));
        let mut missing = std::collections::BTreeSet::new();
        for source in [
            include_str!("main_view.rs"),
            include_str!("files.rs"),
            include_str!("update.rs"),
        ] {
            for suffix in source.split("AppIcon::").skip(1) {
                let name: String = suffix
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                let icon = IconName::ALL
                    .iter()
                    .find(|icon| format!("{icon:?}") == name)
                    .unwrap_or_else(|| panic!("unknown icon {name}"));
                let path = icon.path();
                match assets.load(&path) {
                    Ok(Some(bytes)) if !bytes.is_empty() => {
                        let image = renderer
                            .render_single_frame(&bytes, 1.)
                            .unwrap_or_else(|error| panic!("invalid SVG {path}: {error}"));
                        assert!(
                            image
                                .as_bytes(0)
                                .unwrap()
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .any(|pixel| pixel[3] > 0),
                            "{path} renders completely transparent"
                        );
                    }
                    _ => {
                        missing.insert(path.to_string());
                    }
                }
            }
        }
        assert!(
            missing.is_empty(),
            "UI icons absent from runtime assets: {missing:#?}"
        );
    }

    #[test]
    fn kit_control_icons_are_also_embedded() {
        let assets = super::source();
        for path in gpui_kit::assets::Assets.list("icons/").unwrap() {
            assert!(
                assets.load(&path).unwrap().is_some(),
                "missing Kit control icon {path}"
            );
        }
        assert!(super::validate().is_ok());
    }
}

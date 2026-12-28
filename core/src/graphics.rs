//! What the player may change about the picture under Wine and Proton; the default changes nothing.

use std::process::Command;

use serde::{Deserialize, Serialize};

/// Under Wine on a Retina display; Proton has no counterpart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    /// Drawn in points, and stretched to the display's pixels by macOS.
    Standard,
    /// Drawn in points, and scaled to the display's pixels by MetalFX.
    Metalfx,
    /// Drawn in the display's own pixels.
    Retina,
}

fn default_game_mode() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Graphics {
    /// Frames per second; 0 sets no limit.
    pub frame_limit: u32,
    /// No selection leaves the Wine prefix's Retina setting alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<Resolution>,
    pub hud: bool,
    #[serde(default = "default_game_mode")]
    pub game_mode: bool,
    /// Map macOS Option keys to Windows Alt in Wine.
    pub option_is_alt: bool,
    /// Map macOS Command keys to Windows Ctrl in Wine.
    pub command_is_ctrl: bool,
}

impl Default for Graphics {
    fn default() -> Self {
        Self {
            frame_limit: 0,
            resolution: None,
            hud: false,
            game_mode: true,
            option_is_alt: false,
            command_is_ctrl: false,
        }
    }
}

impl Graphics {
    /// For DXMT, which draws Direct3D with Metal.
    pub fn apply_wine(&self, command: &mut Command) {
        if self.frame_limit > 0 {
            command.env(
                "DXMT_CONFIG",
                format!("d3d11.preferredMaxFrameRate={};", self.frame_limit),
            );
        }
        if self.resolution == Some(Resolution::Metalfx) {
            command.env("DXMT_METALFX_SPATIAL_SWAPCHAIN", "1");
        }
        if self.hud {
            command.env("MTL_HUD_ENABLED", "1");
        }
    }

    /// For DXVK, which draws Direct3D with Vulkan.
    pub fn apply_proton(&self, command: &mut Command) {
        if self.frame_limit > 0 {
            command.env(
                "DXVK_CONFIG",
                format!("dxvk.maxFrameRate={};", self.frame_limit),
            );
        }
        if self.hud {
            command.env("DXVK_HUD", "fps,frametimes");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(apply: impl Fn(&mut Command)) -> Vec<String> {
        let mut command = Command::new("game");
        apply(&mut command);
        command
            .get_envs()
            .map(|(key, value)| {
                format!(
                    "{}={}",
                    key.to_string_lossy(),
                    value.unwrap().to_string_lossy()
                )
            })
            .collect()
    }

    #[test]
    fn the_default_changes_nothing() {
        let graphics: Graphics = serde_json::from_str("{}").unwrap();
        assert_eq!(graphics, Graphics::default());
        assert!(
            serde_json::to_value(graphics)
                .unwrap()
                .get("resolution")
                .is_none()
        );
        assert!(graphics.game_mode);
        assert!(!graphics.option_is_alt);
        assert!(!graphics.command_is_ctrl);
        assert!(env(|command| graphics.apply_wine(command)).is_empty());
        assert!(env(|command| graphics.apply_proton(command)).is_empty());
    }

    #[test]
    fn each_setting_reaches_the_layer_that_draws() {
        let graphics: Graphics = serde_json::from_str(
            r#"{"frame_limit":60,"resolution":"metalfx","hud":true,"game_mode":false,"option_is_alt":true,"command_is_ctrl":true}"#,
        )
        .unwrap();
        assert!(!graphics.game_mode);
        assert!(graphics.option_is_alt);
        assert!(graphics.command_is_ctrl);
        assert_eq!(
            env(|command| graphics.apply_wine(command)),
            [
                "DXMT_CONFIG=d3d11.preferredMaxFrameRate=60;",
                "DXMT_METALFX_SPATIAL_SWAPCHAIN=1",
                "MTL_HUD_ENABLED=1",
            ]
        );
        assert_eq!(
            env(|command| graphics.apply_proton(command)),
            [
                "DXVK_CONFIG=dxvk.maxFrameRate=60;",
                "DXVK_HUD=fps,frametimes"
            ]
        );
    }
}

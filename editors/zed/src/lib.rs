// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use zed_extension_api::{self as zed, settings::LspSettings, Result};

struct MoraExtension;

impl zed::Extension for MoraExtension {
    fn new() -> Self {
        Self
    }

    fn language_server_command(
        &mut self,
        language_server_id: &zed::LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<zed::Command> {
        let lsp_settings = LspSettings::for_worktree(language_server_id.as_ref(), worktree).ok();
        let binary_settings = lsp_settings.as_ref().and_then(|s| s.binary.as_ref());

        let command = match binary_settings.and_then(|b| b.path.clone()) {
            Some(custom_path) => custom_path,
            None => worktree.which("mora").ok_or_else(|| {
                "mora binary not found in PATH; install mora or set lsp.mora-lsp.binary.path in Zed settings.json".to_string()
            })?,
        };

        let args = binary_settings
            .and_then(|b| b.arguments.clone())
            .unwrap_or_else(|| vec!["lsp".to_string()]);

        Ok(zed::Command {
            command,
            args,
            env: Default::default(),
        })
    }
}

zed::register_extension!(MoraExtension);

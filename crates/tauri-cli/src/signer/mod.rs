// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use crate::Result;
use clap::{Parser, Subcommand};

mod generate;
mod manifest;
mod sign;

#[derive(Parser)]
#[clap(
  author,
  version,
  about = "Generate signing keys for Tauri updater, sign files, or build release manifests",
  subcommand_required(true),
  arg_required_else_help(true)
)]
pub struct Cli {
  #[clap(subcommand)]
  command: Commands,
}

#[derive(Subcommand)]
enum Commands {
  Sign(sign::Options),
  Generate(generate::Options),
  Manifest(manifest::Options),
}

pub fn command(cli: Cli) -> Result<()> {
  match cli.command {
    Commands::Sign(options) => sign::command(options)?,
    Commands::Generate(options) => generate::command(options)?,
    Commands::Manifest(options) => manifest::command(options)?,
  }
  Ok(())
}

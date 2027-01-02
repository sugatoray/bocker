//! `compose create`, and the options that it shares with `compose up`.

use anyhow::Result;
use clap::{Args, ValueEnum};

use super::{
    project::Loaded,
    scale,
    up::{Hooks, Images, Plan, Recreate, Start, lock_project, selection},
};
use crate::{registry::PullPolicy, store::Store};

/// How containers come to be.
#[derive(Args)]
pub struct Creation {
    /// Build the images of the services first
    #[arg(long)]
    build: bool,
    /// Never build an image
    #[arg(long, conflicts_with = "build")]
    no_build: bool,
    /// Replace the containers of the services, changed or not
    #[arg(long)]
    force_recreate: bool,
    /// Keep the containers there are, even if their service changed
    #[arg(long, conflicts_with = "force_recreate")]
    pub no_recreate: bool,
    /// Don't print the pulled images
    #[arg(long)]
    quiet_pull: bool,
    /// Print nothing of a build, except the output of a step that fails
    #[arg(long)]
    pub quiet_build: bool,
    /// Remove the containers of services that the files no longer have
    #[arg(long)]
    pub remove_orphans: bool,
    /// Give SERVICE this number of containers, whatever the file says; may be
    /// repeated
    #[arg(long, value_name = "SERVICE=NUM")]
    pub scale: Vec<String>,
    /// Answer yes to all questions. Bocker asks none here
    #[arg(short = 'y', long = "yes")]
    _yes: bool,
}

impl Creation {
    pub fn images(&self, pull: Option<PullPolicy>) -> Images {
        Images {
            build: if self.build {
                Some(true)
            } else {
                self.no_build.then_some(false)
            },
            pull,
            quiet: self.quiet_pull,
            quiet_build: self.quiet_build,
        }
    }

    pub fn recreate(&self) -> Recreate {
        if self.force_recreate {
            Recreate::Always
        } else {
            self.unforced()
        }
    }

    /// For the services that the others depend on.
    pub fn unforced(&self) -> Recreate {
        if self.no_recreate {
            Recreate::Never
        } else {
            Recreate::Changed
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Pull {
    Always,
    Missing,
    Never,
    /// Build the image, if the service has a build
    Build,
}

#[derive(Args)]
pub struct CreateServices {
    #[command(flatten)]
    creation: Creation,
    /// When to pull the images [default: what each service says]
    #[arg(long, value_enum)]
    pull: Option<Pull>,
    pub(super) services: Vec<String>,
}

pub fn run(store: &Store, mut loaded: Loaded, options: &CreateServices) -> Result<()> {
    let CreateServices {
        creation, services, ..
    } = options;
    let scales = scale::options(&creation.scale)?;
    let selected = selection(&mut loaded, services)?;
    loaded.project.set_replicas(&scales, &selected)?;
    let _lock = lock_project(store, &loaded.name)?;
    let mut images = creation.images(match options.pull {
        Some(Pull::Always) => Some(PullPolicy::Always),
        Some(Pull::Missing) => Some(PullPolicy::Missing),
        Some(Pull::Never) => Some(PullPolicy::Never),
        Some(Pull::Build) | None => None,
    });
    if matches!(options.pull, Some(Pull::Build)) && images.build.is_none() {
        images.build = Some(true);
    }
    let plan = Plan {
        images,
        recreate: creation.recreate(),
        dependencies: creation.unforced(),
        start: false,
        ..Plan::default()
    };
    let mut start = Start::new(store, &loaded, &selected, services, plan)?;
    start.prepare()?;
    loaded.settle_orphans(store, creation.remove_orphans, None)?;
    start.run(&Hooks::none())
}

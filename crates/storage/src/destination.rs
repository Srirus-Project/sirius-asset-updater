//! A resolved provider, opened to receive the objects of one publication.
use super::{backend::PublicReadPolicy, config::Provider, target::Target};
use opendal::Operator;
use sirius_asset_core::{region::Region, Error};
use std::path::Path;

pub(super) struct Destination {
    pub(super) target: Target,
    operator: Operator,
    public: Option<Operator>,
    policy: PublicReadPolicy,
}
impl Destination {
    /// `input` is the export to publish; `id` names the publication.
    pub(super) fn open(
        provider: &Provider,
        input: &Path,
        region: Region,
        id: &str,
    ) -> Result<Self, Error> {
        let operator = provider.backend.operator(input, false)?;
        let policy = PublicReadPolicy::of(&provider.backend)?;
        let public = if policy.selects() {
            Some(provider.backend.operator(input, true)?)
        } else {
            None
        };
        Ok(Self {
            target: provider.target(region, id)?,
            operator,
            public,
            policy,
        })
    }
    /// The operator for everything but writes.
    pub(super) fn operator(&self) -> &Operator {
        &self.operator
    }
    /// The operator that writes the object at `path`: public-read when the policy selects it.
    pub(super) fn writer(&self, path: &str) -> &Operator {
        if self.policy.matches(path) {
            self.public.as_ref().unwrap_or(&self.operator)
        } else {
            &self.operator
        }
    }
    /// The object key of a path below the prefix of the target.
    pub(super) fn key(&self, path: &str) -> String {
        format!("{}/{path}", self.target.prefix)
    }
}

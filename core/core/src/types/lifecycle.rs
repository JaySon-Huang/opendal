// Licensed to the Apache Software Foundation (ASF) under one
// or more contributor license agreements.  See the NOTICE file
// distributed with this work for additional information
// regarding copyright ownership.  The ASF licenses this file
// to you under the Apache License, Version 2.0 (the
// "License"); you may not use this file except in compliance
// with the License.  You may obtain a copy of the License at
//
//   http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing,
// software distributed under the License is distributed on an
// "AS IS" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY
// KIND, either express or implied.  See the License for the
// specific language governing permissions and limitations
// under the License.

use crate::raw::Timestamp;

/// Bucket lifecycle configuration.
///
/// A lifecycle configuration is a list of rules that the storage service
/// applies to the bucket as a whole. Setting a lifecycle configuration
/// replaces the entire configuration stored by the service; rules configured
/// out-of-band are lost. Read the current configuration with
/// `Operator::get_lifecycle` first when merging rules.
///
/// Check [`crate::Capability::lifecycle`] before using lifecycle operations.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LifecycleConfig {
    rules: Vec<LifecycleRule>,
}

impl LifecycleConfig {
    /// Create a new empty `LifecycleConfig`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a rule to the configuration.
    pub fn with_rule(mut self, rule: LifecycleRule) -> Self {
        self.rules.push(rule);
        self
    }

    /// Return the rules of the configuration.
    pub fn rules(&self) -> &[LifecycleRule] {
        &self.rules
    }
}

/// A bucket lifecycle rule.
///
/// The rule applies to objects whose names start with `prefix` (all objects
/// when unset) and performs at least one action: `expiration` or `transition`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LifecycleRule {
    id: Option<String>,
    enabled: bool,
    prefix: Option<String>,
    expiration: Option<Expiration>,
    transition: Option<Transition>,
}

impl LifecycleRule {
    /// Create a new `LifecycleRule` without an id.
    ///
    /// Use [`LifecycleRule::with_id`] to assign one. The id must be unique
    /// within a configuration; services that do not support ids may ignore it.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the id of the rule.
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Set whether the rule is enabled. Disabled rules are stored by the
    /// service but not applied.
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Restrict the rule to objects under the given prefix.
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = Some(prefix.into());
        self
    }

    /// Set the expiration action.
    pub fn with_expiration(mut self, expiration: Expiration) -> Self {
        self.expiration = Some(expiration);
        self
    }

    /// Set the transition action.
    pub fn with_transition(mut self, transition: Transition) -> Self {
        self.transition = Some(transition);
        self
    }

    /// Return the id of the rule.
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// Return whether the rule is enabled.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Return the prefix the rule applies to.
    pub fn prefix(&self) -> Option<&str> {
        self.prefix.as_deref()
    }

    /// Return the expiration action.
    pub fn expiration(&self) -> Option<&Expiration> {
        self.expiration.as_ref()
    }

    /// Return the transition action.
    pub fn transition(&self) -> Option<&Transition> {
        self.transition.as_ref()
    }
}

/// Expire (delete) objects that match the rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Expiration {
    days: Option<u64>,
    date: Option<Timestamp>,
}

impl Expiration {
    /// Expire objects the given number of days after they were created.
    pub fn after_days(days: u64) -> Self {
        Self {
            days: Some(days),
            date: None,
        }
    }

    /// Expire objects at the given instant.
    pub fn at_date(date: Timestamp) -> Self {
        Self {
            days: None,
            date: Some(date),
        }
    }

    /// Return the number of days after creation when objects expire.
    pub fn days(&self) -> Option<u64> {
        self.days
    }

    /// Return the instant when objects expire.
    pub fn date(&self) -> Option<Timestamp> {
        self.date
    }
}

/// Transition objects that match the rule to another storage class.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transition {
    days: Option<u64>,
    date: Option<Timestamp>,
    storage_class: String,
}

impl Transition {
    /// Transition objects the given number of days after they were created.
    pub fn after_days(days: u64, storage_class: impl Into<String>) -> Self {
        Self {
            days: Some(days),
            date: None,
            storage_class: storage_class.into(),
        }
    }

    /// Transition objects at the given instant.
    pub fn at_date(date: Timestamp, storage_class: impl Into<String>) -> Self {
        Self {
            days: None,
            date: Some(date),
            storage_class: storage_class.into(),
        }
    }

    /// Return the number of days after creation when objects transition.
    pub fn days(&self) -> Option<u64> {
        self.days
    }

    /// Return the instant when objects transition.
    pub fn date(&self) -> Option<Timestamp> {
        self.date
    }

    /// Return the storage class objects transition to.
    ///
    /// The accepted values are vendor specific, for example `GLACIER` on
    /// AWS S3 or `Archive` on Alibaba Cloud OSS.
    pub fn storage_class(&self) -> &str {
        &self.storage_class
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lifecycle_config_builder() {
        let config = LifecycleConfig::new().with_rule(
            LifecycleRule::new()
                .with_id("expire-temp")
                .with_enabled(true)
                .with_prefix("temp/")
                .with_expiration(Expiration::after_days(7))
                .with_transition(Transition::after_days(30, "GLACIER")),
        );

        assert_eq!(config.rules().len(), 1);
        let rule = &config.rules()[0];
        assert_eq!(rule.id(), Some("expire-temp"));
        assert!(rule.enabled());
        assert_eq!(rule.prefix(), Some("temp/"));
        assert_eq!(rule.expiration().unwrap().days(), Some(7));
        assert_eq!(rule.transition().unwrap().days(), Some(30));
        assert_eq!(rule.transition().unwrap().storage_class(), "GLACIER");
    }
}

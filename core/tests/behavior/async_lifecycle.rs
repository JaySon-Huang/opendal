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

use anyhow::Result;
use opendal::ErrorKind;

use crate::*;

pub fn tests(op: &Operator, tests: &mut Vec<Trial>) {
    let cap = op.info().capability();

    // Lifecycle operations mutate the configuration of the whole bucket, so
    // they must not run concurrently with each other: keep them in one test.
    if cap.lifecycle {
        tests.extend(async_trials!(op, test_lifecycle_roundtrip))
    }
}

/// set_lifecycle/get_lifecycle/delete_lifecycle round trip.
///
/// The stored configuration is normalized by services, so the assertions are
/// semantic instead of byte equality.
pub async fn test_lifecycle_roundtrip(op: Operator) -> Result<()> {
    // Make sure the bucket starts without a lifecycle configuration.
    op.delete_lifecycle().await?;

    let config = LifecycleConfig::new().with_rule(
        LifecycleRule::new()
            .with_id("expire-temp")
            .with_enabled(true)
            .with_prefix("temp/")
            .with_expiration(Expiration::after_days(7)),
    );
    op.set_lifecycle(config).await?;

    let current = op.get_lifecycle().await?;
    assert_eq!(
        current.rules().len(),
        1,
        "rules must round trip: {current:?}"
    );
    let rule = &current.rules()[0];
    assert!(rule.enabled(), "rule must stay enabled");
    assert_eq!(rule.prefix(), Some("temp/"));
    assert_eq!(
        rule.expiration().and_then(|e| e.days()),
        Some(7),
        "expiration must round trip"
    );

    // Setting a new configuration replaces the existing one.
    let config = LifecycleConfig::new().with_rule(
        LifecycleRule::new()
            .with_id("expire-logs")
            .with_enabled(false)
            .with_prefix("logs/")
            .with_expiration(Expiration::after_days(1)),
    );
    op.set_lifecycle(config).await?;

    let current = op.get_lifecycle().await?;
    assert_eq!(
        current.rules().len(),
        1,
        "rules must be replaced: {current:?}"
    );
    let rule = &current.rules()[0];
    assert!(!rule.enabled(), "disabled rule must round trip");
    assert_eq!(rule.prefix(), Some("logs/"));
    assert_eq!(rule.expiration().and_then(|e| e.days()), Some(1));

    op.delete_lifecycle().await?;

    let err = op
        .get_lifecycle()
        .await
        .expect_err("get_lifecycle must return NotFound after delete");
    assert_eq!(err.kind(), ErrorKind::NotFound);

    Ok(())
}

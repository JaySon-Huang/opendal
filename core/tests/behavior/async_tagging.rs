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

use std::collections::HashMap;
use std::str::FromStr;
use std::time::Duration;

use anyhow::Result;
use reqwest::Url;

use crate::*;

pub fn tests(op: &Operator, tests: &mut Vec<Trial>) {
    let cap = op.info().capability();

    if cap.read && cap.write && cap.tagging {
        tests.extend(async_trials!(
            op,
            test_get_tagging_empty,
            test_write_with_tagging_roundtrip,
            test_set_tagging_roundtrip,
            test_set_tagging_overwrite,
            test_delete_tagging,
            test_presign_write_with_tagging
        ))
    }
}

/// The tagging of a freshly written object without tags is empty.
pub async fn test_get_tagging_empty(op: Operator) -> Result<()> {
    let (path, content, _) = TEST_FIXTURE.new_file(op.clone());
    op.write(&path, content).await?;

    let tags = op.get_tagging(&path).await?;
    assert!(tags.is_empty());

    Ok(())
}

/// Tags attached at write time can be read back.
pub async fn test_write_with_tagging_roundtrip(op: Operator) -> Result<()> {
    let (path, content, _) = TEST_FIXTURE.new_file(op.clone());
    op.write_with(&path, content)
        .tagging(vec![("env".to_string(), "prod".to_string())])
        .await?;

    let tags = op.get_tagging(&path).await?;
    assert_eq!(
        tags,
        HashMap::from([("env".to_string(), "prod".to_string())])
    );

    Ok(())
}

/// set_tagging attaches tags to an existing object.
pub async fn test_set_tagging_roundtrip(op: Operator) -> Result<()> {
    let (path, content, _) = TEST_FIXTURE.new_file(op.clone());
    op.write(&path, content).await?;

    op.set_tagging(&path, [("stage".to_string(), "temp".to_string())])
        .await?;
    let tags = op.get_tagging(&path).await?;
    assert_eq!(
        tags,
        HashMap::from([("stage".to_string(), "temp".to_string())])
    );

    Ok(())
}

/// set_tagging replaces the entire tag set.
pub async fn test_set_tagging_overwrite(op: Operator) -> Result<()> {
    let (path, content, _) = TEST_FIXTURE.new_file(op.clone());
    op.write(&path, content).await?;

    op.set_tagging(&path, [("stage".to_string(), "temp".to_string())])
        .await?;
    op.set_tagging(&path, [("tier".to_string(), "archive".to_string())])
        .await?;

    let tags = op.get_tagging(&path).await?;
    assert_eq!(
        tags,
        HashMap::from([("tier".to_string(), "archive".to_string())])
    );

    Ok(())
}

/// delete_tagging removes all tags from an object.
pub async fn test_delete_tagging(op: Operator) -> Result<()> {
    let (path, content, _) = TEST_FIXTURE.new_file(op.clone());
    op.write(&path, content).await?;

    op.set_tagging(&path, [("env".to_string(), "prod".to_string())])
        .await?;
    op.delete_tagging(&path).await?;

    let tags = op.get_tagging(&path).await?;
    assert!(tags.is_empty());

    Ok(())
}

/// Presign write carrying tags should sign the tagging header and the tags
/// should land on the uploaded object.
pub async fn test_presign_write_with_tagging(op: Operator) -> Result<()> {
    let cap = op.info().capability();
    if !cap.presign || !cap.presign_write || !cap.write_with_tagging {
        return Ok(());
    }

    let path = uuid::Uuid::new_v4().to_string();
    let content = vec![b'p'; 1024];

    let opts = options::WriteOptions {
        tags: Some(HashMap::from([("env".to_string(), "prod".to_string())])),
        ..Default::default()
    };
    let signed_req = op
        .presign_write_options(&path, Duration::from_secs(3600), opts)
        .await?;

    let client = reqwest::Client::new();
    let mut req = client.request(
        signed_req.method().clone(),
        Url::from_str(&signed_req.uri().to_string()).expect("must be valid url"),
    );
    for (k, v) in signed_req.header() {
        req = req.header(k, v);
    }
    req = req.header(http::header::CONTENT_LENGTH, content.len());
    req = req.body(reqwest::Body::from(content));

    let resp = req.send().await.expect("send request must succeed");
    assert!(
        resp.status().is_success(),
        "presign write with tagging must succeed"
    );

    let tags = op.get_tagging(&path).await?;
    assert_eq!(
        tags,
        HashMap::from([("env".to_string(), "prod".to_string())])
    );

    op.delete(&path).await.expect("delete must succeed");
    Ok(())
}

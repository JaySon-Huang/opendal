## Capabilities

Depending on its configuration and the backing system, this service can expose:

- [ ] create_dir
- [x] stat
- [x] read
- [x] write
- [x] delete
- [x] list
- [x] copy
- [x] tagging
- [x] lifecycle
- [ ] rename
- [x] presign

Inspect the effective capability set with [`opendal_core::Operator::info`] and
[`opendal_core::OperatorInfo::capability`] after building an operator.

## Object tagging

OSS supports object tagging. Attach tags at write time through
[`opendal_core::Operator::write_with`]'s `.tagging(...)` (the `x-oss-tagging`
header), or manage the tags of existing objects with
[`opendal_core::Operator::get_tagging`], [`opendal_core::Operator::set_tagging`],
and [`opendal_core::Operator::delete_tagging`].

Tags are not part of the metadata returned by stat; read them with
[`opendal_core::Operator::get_tagging`].

## Bucket lifecycle

OSS supports bucket lifecycle configurations. Use
[`opendal_core::Operator::set_lifecycle`], [`opendal_core::Operator::get_lifecycle`],
and [`opendal_core::Operator::delete_lifecycle`] to manage the configuration of
the bucket the operator points to.

`set_lifecycle` replaces the entire configuration; rules configured
out-of-band are lost. `get_lifecycle` returns
[`opendal_core::ErrorKind::NotFound`] when no configuration exists. The
minimal rule model supports a prefix filter with expiration and transition
actions; `transition.storage_class` accepts vendor-specific storage class
strings (for example `IA` or `Archive`).

## Configuration

Use [`crate::OssConfig`] for serializable configuration and this builder's
methods for direct construction. The field and method documentation defines
accepted values, defaults, and environment interaction.

## Example

### Via Builder

```rust,no_run
use opendal_core::Operator;
use opendal_core::Result;
use opendal_service_oss::Oss;

#[tokio::main]
async fn main() -> Result<()> {
    // Create OSS backend builder.
    let mut builder = Oss::default()
        // Set the root for oss, all operations will happen under this root.
        //
        // NOTE: the root must be absolute path.
        .root("/path/to/dir")
        // Set the bucket name, this is required.
        .bucket("test")
        // Set the endpoint.
        //
        // For example:
        // - "https://oss-ap-northeast-1.aliyuncs.com"
        // - "https://oss-hangzhou.aliyuncs.com"
        .endpoint("https://oss-cn-beijing.aliyuncs.com")
        // Set the access_key_id and access_key_secret.
        //
        // OpenDAL will try load credential from the env.
        // If credential not set and no valid credential in env, OpenDAL will
        // send request without signing like anonymous user.
        .access_key_id("access_key_id")
        .access_key_secret("access_key_secret");

    let op: Operator = Operator::new(builder)?;

    Ok(())
}
```

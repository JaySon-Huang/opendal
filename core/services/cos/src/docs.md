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

COS supports object tagging. Attach tags at write time through
[`opendal_core::Operator::write_with`]'s `.tagging(...)` (the `x-cos-tagging`
header), or manage the tags of existing objects with
[`opendal_core::Operator::get_tagging`], [`opendal_core::Operator::set_tagging`],
and [`opendal_core::Operator::delete_tagging`].

Tags are not part of the metadata returned by stat; read them with
[`opendal_core::Operator::get_tagging`].

## Bucket lifecycle

COS supports bucket lifecycle configurations. Use
[`opendal_core::Operator::set_lifecycle`], [`opendal_core::Operator::get_lifecycle`],
and [`opendal_core::Operator::delete_lifecycle`] to manage the configuration of
the bucket the operator points to.

`set_lifecycle` replaces the entire configuration; rules configured
out-of-band are lost. `get_lifecycle` returns
[`opendal_core::ErrorKind::NotFound`] when no configuration exists. The
minimal rule model supports a prefix filter with expiration and transition
actions; `transition.storage_class` accepts vendor-specific storage class
strings (for example `STANDARD_IA` or `Archive`).

## Configuration

Use [`crate::CosConfig`] for serializable configuration and this builder's
methods for direct construction. The field and method documentation defines
accepted values, defaults, and environment interaction.

## Example

### Via Builder

```rust,no_run
use opendal_core::Operator;
use opendal_core::Result;
use opendal_service_cos::Cos;

#[tokio::main]
async fn main() -> Result<()> {
    // create backend builder
    let mut builder = Cos::default()
        // set the storage bucket for OpenDAL
        .bucket("test")
        // set the endpoint for OpenDAL
        .endpoint("https://cos.ap-singapore.myqcloud.com")
        // Set the access_key_id and secret_access_key.
        //
        // OpenDAL will try load credential from the env.
        // If credential not set and no valid credential in env, OpenDAL will
        // send request without signing like anonymous user.
        .secret_id("secret_id")
        .secret_key("secret_access_key");

    let op: Operator = Operator::new(builder)?;

    Ok(())
}
```

- Proposal Name: `object_tagging_and_lifecycle`
- Start Date: 2026-08-28
- RFC PR: [apache/opendal#0000](https://github.com/apache/opendal/pull/0000)
- Tracking Issue: [apache/opendal#0000](https://github.com/apache/opendal/issues/0000)

# 摘要

为 OpenDAL 增加两项管理平面能力：

1. **对象标签（Object tagging）**——写入对象时设置键值对标签，并通过
   `get_tagging` / `set_tagging` / `delete_tagging` 三个新操作管理既有对象的标签。
2. **桶生命周期管理（Bucket lifecycle management）**——整体设置 / 读取 / 删除桶的
   生命周期配置（最小核心模型：prefix 过滤 + expiration + transition）。

这两项能力放在同一份 RFC 中提出，原因是：真实场景中，对象标签往往是为了**驱动生命周期规则**
而打上的——写对象时带上 `env=prod` 或 `retention=30d` 这类标签，之后再让一条生命周期规则精准地
过期或转储这一子集对象。若把它们拆开，生命周期的 `tag` 过滤维度就无法通过 OpenDAL 表达。

# 动机

## 为什么要做？

OpenDAL 的 `Capability` 与 `OpWrite`/`OpStat`/`OpDelete` 抽象覆盖的是**数据平面**
（读/写/列/删/预签名），但**没有对象标签或桶生命周期的概念**。然而 OpenDAL 接入的每一个
主流对象存储厂商都已经支持这两类能力：

- AWS S3：`x-amz-tagging` + `PutBucketLifecycleConfiguration`（Transition / Expiration /
  NoncurrentVersion* / AbortIncompleteMultipartUpload）。
- 阿里云 OSS、腾讯云 COS、华为云 OBS、火山引擎 TOS、Backblaze B2：S3 兼容的生命周期 + 标签。
- 谷歌 GCS：Object Lifecycle Management + 对象 metadata labels。
- Azure Blob / Data Lake：lifecycle 分层 + Blob Index Tags（`x-ms-tags`）。

所以 OpenDAL 目前迫使用户为了对象存储里最常见的两类降本功能，降级到原生厂商 SDK。

## 为什么是降本功能（成本动机）

对象存储按**存储量 + 请求 + 取回**三维计费，其中存储费随数据量线性增长且长期累积。
生命周期通过两个正交的动作压低这笔账：

1. **存储类转换（Transition）降低存储单价**。数据一旦变冷，生命周期规则可自动把它从
   Standard 滑向 IA / Archive / Deep Archive，冷数据存储费可降 **90%+**。
2. **过期删除（Expiration）消灭不再需要的存储**。日志、临时产物、处理中间文件都有天然
   留存窗口，过期即把对应存储费归零。
3. **清理中断分片与历史版本**堵住"看不见但仍计费"的泄漏。

**约束（决定规则设计）**：转换有最小存储时长罚款与取回费，故正确用法是"按访问频率降温"——
这正是**前缀 / 标签 / 大小过滤必须和 Transition 配合**的原因，也论证了本 RFC 将 tagging 与
lifecycle 合并提出的必要性。

## 使用场景

- 自动清理临时/处理中间产物：写时打 `stage=temp`，再由生命周期规则在 N 天后删除。
- 按业务维度对冷数据降成本：打 `tier=archive`，把匹配对象转储到低频/归档存储类。
- 合规留存：打 `retention=365d`，窗口到期后过期。

## 上游现状

- `apache/opendal#4075`「feature: Add file tags support」（长期 open、无讨论）主张*通用*
  「file tags」概念。本 RFC 把 tagging 定位为**对象存储标签**（S3 `x-amz-tagging` 系列），
  并把 `#4075` 视为相关先验。
- upstream 上不存在关于桶生命周期管理的 issue、discussion 或 RFC——属于空白领域。

# 用户视角说明

```rust
use opendal::Operator;

// 1. 写时设置标签（镜像已有的 `write_with_user_metadata`）
op.write("logs/app.log")
    .tagging(vec![("env".to_string(), "prod".to_string())])
    .await?;

// 2. 管理既有对象的标签（需要 Capability::tagging）
let tags = op.get_tagging("logs/app.log").await?;           // HashMap<String, String>
op.set_tagging("logs/app.log", [("tier", "archive")]).await?; // 整体替换标签集
op.delete_tagging("logs/app.log").await?;                     // 删除全部标签

// 3. 配置一条按前缀过滤的桶生命周期（最小核心模型）
let cfg = LifecycleConfig::new().with_rule(
    LifecycleRule::new()
        .with_id("expire-temp")
        .with_enabled(true)
        .with_prefix("temp/")
        .with_expiration(Expiration::after_days(7)),
);

op.set_lifecycle(cfg)?;      // 替换桶的完整配置
let cfg = op.get_lifecycle()?; // 读回（未配置时返回 NotFound）
op.delete_lifecycle()?;        // 删除所有规则
```

用户把 tagging 与 lifecycle 视为一个工作流：「现在打标签，以后过期」。两者都是位于既有
数据平面 `Operator` API 之旁的管理平面操作，且在不支持的服务上优雅降级为 `Unsupported`。

# 技术细节说明

## 标签（Tagging）

标签值**不会**出现在 `stat` 的 `Metadata` 中：S3 家族的 HeadObject/GetObject 只返回
`x-amz-tagging-count`（计数），不含键值，键值只能通过 GetObjectTagging 专用 API 读取。
因此 `Metadata` 保持不变，读取统一走 `get_tagging`。

- `core/core/src/raw/ops.rs`：`OpWrite` 增加 `tags: Option<HashMap<String, String>>`
  （镜像已有的 `user_metadata` 字段）；新增 `OpGetTagging`、`OpSetTagging`、`OpDeleteTagging`。
- `core/core/src/raw/rps.rs`：新增 `RpGetTagging { tags }`、`RpSetTagging`、`RpDeleteTagging`。
- `core/core/src/raw/operation.rs`：新增 `Operation::GetTagging/SetTagging/DeleteTagging`。
- `core/core/src/raw/accessor.rs`：`raw::Service` trait 新增三个方法，默认实现返回
  `ErrorKind::Unsupported`（镜像 `restore`）；`ServiceDyn` 增加对应的必需 `*_dyn` 方法与
  blanket impl / `Arc<T>` 桥接。**所有 layer 需要手工补转发**（本仓库 layer 均手工实现
  `Service`，默认实现会被最外层截获）。
- `core/core/src/types/capability.rs`：`write_with_tagging: bool`（写时打标）与
  `tagging: bool`（对象标签操作）。
- `core/core/src/types/options.rs`：`WriteOptions.tags`；`operator_futures.rs` 中
  `FutureWrite` / `FutureWriter` 增加 `.tagging(...)` builder。
- `Operator` 公开 `get_tagging(path)` / `set_tagging(path, tags)` / `delete_tagging(path)`，
  blocking `Operator` 提供对应包装。
- `core/core/src/layers/correctness_check.rs` 与 `core/layers/capability-check`：
  按 capability 提前返回 `Unsupported`。
- `core/layers/foyer`：缓存层将 `capability.tagging` 置 false 并直接拒绝。

### 服务端映射

- **s3**：`x-amz-tagging: k1=v1&k2=v2`（键值 URL 编码）注入 `PutObject` 与
  `CreateMultipartUpload`；`Get/Put/DeleteObjectTagging` 走 `/{key}?tagging` 子资源，
  XML（`Tagging/TagSet/Tag`）用 quick-xml serde。S3 Express One Zone 不支持，capability 置 false。
- **oss**：`x-oss-tagging` header + `?tagging` 子资源。
- **cos**：`x-cos-tagging` header（含 multipart initiate）+ `?tagging` 子资源。

## 生命周期（Lifecycle）

生命周期是**桶级、整配置** API（S3 及所有兼容厂商在 `Put` 时整体替换配置）。它不是
per-operation 的能力开关，而是 `raw::Service` 上的三个新方法：

```rust
async fn set_lifecycle(&self, ctx: &OperationContext, args: OpSetLifecycle) -> Result<RpSetLifecycle>;
async fn get_lifecycle(&self, ctx: &OperationContext, args: OpGetLifecycle) -> Result<RpGetLifecycle>;
async fn delete_lifecycle(&self, ctx: &OperationContext, args: OpDeleteLifecycle) -> Result<RpDeleteLifecycle>;
```

默认实现返回 `Error::new(ErrorKind::Unsupported, ...)`，使现存约 65 个服务无需改动即可编译；
公开类型建议放在 `core/core/src/types/lifecycle.rs`：

```rust
pub struct LifecycleConfig { rules: Vec<LifecycleRule> }

pub struct LifecycleRule {
    pub id: String,
    pub enabled: bool,
    pub prefix: Option<String>,              // 过滤：对象前缀
    pub expiration: Option<Expiration>,      // 当前版本过期删除
    pub transition: Option<Transition>,      // 当前版本转储到指定存储类
}

pub struct Expiration { days: Option<u64>, date: Option<Timestamp> }
pub struct Transition { days: u64, storage_class: String }   // storage_class 为厂商字符串
```

最小核心：暂不含 Tag/Size 过滤、`NoncurrentVersion*` 与 `AbortIncompleteMultipartUpload`，
作为后续演进。`Operator` 暴露 `set_lifecycle` / `get_lifecycle` / `delete_lifecycle`；
对未配置生命周期配置的桶执行 `get_lifecycle` 返回 `ErrorKind::NotFound`。

### 服务端映射

- **s3**：`Put/Get/DeleteBucketLifecycle`（`/?lifecycle`），GET 解析同时接受
  `Filter{Prefix}` 与 legacy 顶层 `Prefix`；`NoSuchLifecycleConfiguration` → `NotFound`。
- **oss**（顶层 Prefix XML 风格）、**cos**（Filter 风格）：各 fork 内实现。

## 跨厂商映射（首批实现范围）

| 服务 | write_with_tagging | get/set/delete_tagging | lifecycle |
|---|---|---|---|
| s3 | 是（`x-amz-tagging`） | 是 | 是（最小核心） |
| oss | 是（`x-oss-tagging`） | 是 | 是（最小核心） |
| cos | 是（`x-cos-tagging`） | 是 | 是（最小核心） |
| obs / tos / b2 | 待跟进（复制分叉，机械扩展） | 待跟进 | 待跟进 |
| gcs / azure | 语义不同（metadata labels / index tags） | 待讨论 | 待讨论 |
| fs / webdav / kv | 否 | 否 | 否 |

# 缺点

- **管理平面扩张**。OpenDAL 的 `Operator` 刻意是对象粒度的；lifecycle 是桶粒度的。
  加入桶级配置会拓宽表面积，可能引发对其它桶设置（CORS、日志、复制）的诉求。
- **trait 表面积扩大**。6 个新 `Service` 方法需要全部 layer 手工转发（约 25 个 layer），
  diff 面广但机械。
- **跨厂商语义漂移**。`storage_class` 为厂商字符串；`set_lifecycle` 整体替换配置可能
  覆盖带外设置的规则，需在文档中说明读-改-写语义。
- **维护成本**。每个想要一等支持的新后端都要实现映射，否则回退到 `Unsupported`。

# 理由与替代方案

- **为什么是一份 RFC？** 因为动机是「打标签以驱动生命周期」。只提 tagging 的 RFC 会让
  lifecycle 的 `tag` 过滤无法表达；只提 lifecycle 的 RFC 则没有途径打它匹配的标签。
- **为什么不做 stat 读回标签键值？** S3 家族 HEAD/GET 只返回标签计数；键值必须走
  GetObjectTagging 专用 API。`Metadata` 读回对 S3 家族不可行，故读取统一走 `get_tagging`。
- **为什么 lifecycle 先做最小核心？** prefix + expiration + transition 是所有支持生命周期的
  后端的公共交集，类型与 XML 序列化最小；Tag/Size 过滤与 NoncurrentVersion* 可后续增量扩展。
- **替代：S3-only API**。拒绝——OpenDAL 的价值是统一性。
- **替代：经厂商 SDK / `raw::Accessor` 绕过**。今天可行，但违背 OpenDAL 初衷。
- **替代：新建 `Bucket` 类型而非在 `Operator` 上加方法**。考虑过；`Bucket` 概念长期更干净，
  但是更大的抽象改动。本 RFC 为最小侵入把方法放在 `Operator` 上，并把 `Bucket` 列为未来可能。

# 先验（Prior art）

- AWS S3 `PutObjectTagging` / `GetObjectTagging` / `DeleteObjectTagging`（`?tagging`
  子资源）与 `PutBucketLifecycleConfiguration`。
- 阿里云 OSS、腾讯云 COS：S3 兼容的对象标签与生命周期 API。
- GCS Object Lifecycle Management（按前缀/后缀/年龄/大小过滤；无标签过滤）。
- Azure Blob lifecycle policies（按前缀 + 访问/修改时间过滤）与 Blob Index Tags。
- OpenDAL `restore`（#8143）作为新增 `Service` 操作的管线模板。

# 未决问题

1. **GCS / Azure 的标签语义**。映射到 metadata labels（GCS）或 Blob Index Tags（Azure），
   还是声明不支持？需 maintainer 意见。
2. **生命周期的位置**。放在 `Operator` 上的方法（本 RFC）还是未来的 `Bucket` 类型。
3. **lifecycle 过滤维度的能力门控**。后续引入 Tag/Size 过滤时是否增加 per-service
   capability flag，使调用方在发出规则前能探测支持度。

# 未来可能

- 把三个 lifecycle 方法提升为专门的 `Bucket` 抽象。
- lifecycle 引入 Tag / Size 过滤、`NoncurrentVersion*` 与 `AbortIncompleteMultipartUpload`。
- 一旦 `#4075` 解决，把 tagging 扩展到 `fs`（xattr）等本地文件系统场景。

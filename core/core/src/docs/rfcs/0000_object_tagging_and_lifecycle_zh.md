- Proposal Name: `object_tagging_and_lifecycle`
- Start Date: 2026-08-28
- RFC PR: [apache/opendal#0000](https://github.com/apache/opendal/pull/0000)
- Tracking Issue: [apache/opendal#0000](https://github.com/apache/opendal/issues/0000)

# 摘要

为 OpenDAL 增加两项管理平面能力：

1. **对象标签（Object tagging）**——写入对象时设置键值对标签，并从 `Metadata` 读回。
2. **桶生命周期管理（Bucket lifecycle management）**——整体设置 / 读取 / 删除桶的生命周期配置。

这两项能力放在同一份 RFC 中提出，原因是：真实场景中，对象标签往往是为了**驱动生命周期规则**而打上的——写对象时带上 `env=prod` 或 `retention=30d` 这类标签，之后再让一条生命周期规则精准地过期或转储这一子集对象。若把它们拆开，生命周期的 `tag` 过滤维度就无法通过 OpenDAL 表达，用户只能退回厂商 SDK。

# 动机

## 为什么要做？

OpenDAL 的 `Capability` 与 `OpWrite`/`OpStat`/`OpDelete` 抽象覆盖的是**数据平面**（读/写/列/删/预签名），但**完全没有对象标签或桶生命周期的概念**。我们在 `12048da0d` 这个 commit 的 `core/core/src/types/capability.rs` 上做了核实：没有 `tagging` 或 `lifecycle` 能力开关；对整个 `core` 目录（排除 `rfcs/`）搜 `tagging|lifecycle|ObjectTag|set_tag`，在服务代码里零命中。

然而 OpenDAL 接入的每一个主流对象存储厂商**都已经支持这两类能力**：

- AWS S3：`x-amz-tagging` + `PutBucketLifecycleConfiguration`（Transition / Expiration / NoncurrentVersion* / AbortIncompleteMultipartUpload）。
- 阿里云 OSS、腾讯云 COS、华为云 OBS、火山引擎 TOS、Backblaze B2：S3 兼容的生命周期 + 标签。
- 谷歌 GCS：Object Lifecycle Management + 对象 metadata labels。
- Azure Blob / Data Lake：lifecycle 分层 + Blob Index Tags（`x-ms-tags`）。

所以 OpenDAL 目前迫使用户为了对象存储里最常见的两类降本功能，降级到原生厂商 SDK（或 `raw::Accessor`）。

## 为什么是降本功能（成本动机）

对象存储按**存储量 + 请求 + 取回**三维计费，其中存储费随数据量线性增长且长期累积，是账单的主体。生命周期通过两个正交的动作压低这笔账：

1. **存储类转换（Transition）降低存储单价**。S3 默认 `Standard` 类为 `$0.023/GB-月`（us-east-1），而 `Glacier Deep Archive` 仅 `$0.00099/GB-月`，跨度约 **99 倍**。数据一旦变冷，生命周期规则可自动把它从 Standard 滑向 Deep Archive——冷数据单机可省 **90%+** 存储费。
2. **过期删除（Expiration）消灭不再需要的存储**。日志、临时产物、处理中间文件都有天然留存窗口，过期即把对应存储费归零；对日志/备份类整体可降 **80-95%**。
3. **清理中断分片（`AbortIncompleteMultipartUpload`）**与**清理历史版本（`NoncurrentVersionExpiration`）**堵住"看不见但仍计费"的泄漏——版本化桶中"删当前版本"只加 delete marker，字节仍在 noncurrent 版本里继续计费，不清理则存储费不降反升。

**约束（决定规则设计）**：转换有最小存储时长罚款（IA 30 天、Glacier 系 90-180 天）与取回费，故正确用法是"**按访问频率降温**"——这正是**前缀 / 标签 / 大小过滤必须和 Transition 配合**的原因，也直接论证了本 RFC 将 tagging 与 lifecycle 合并提出的必要性：标签用于把"该降温的数据"精确挑出来，使过期/转储规则只命中目标子集。

## 使用场景

- 自动清理临时/处理中间产物：写时打 `stage=temp`，再由生命周期规则在 N 天后删除 `stage=temp` 对象。
- 按业务维度对冷数据降成本：打 `tier=archive`，把匹配对象转储到 Glacier / Deep Archive。
- 合规留存：打 `retention=365d`，窗口到期后过期。

## 上游现状（已核实）

- `apache/opendal#4075`「feature: Add file tags support」（2024-01-26 起 open，正文仅一句话，零讨论，无 assignee）——唯一现存的 tag 相关 issue，且已停滞。它主张的是*通用*「file tags」概念，而非 S3 对象标签概念。
- upstream 上不存在关于桶生命周期管理的 issue、discussion 或 RFC——属于空白领域。

本 RFC 刻意把 tagging 定位为**对象存储标签**（S3 `x-amz-tagging` 系列），并把 `#4075` 视为相关先验而非阻塞项；详见*未决问题*。

# 用户视角说明

```rust
use opendal::Operator;

// 1. 写时设置标签（镜像已有的 `write_with_user_metadata`）
op.write("logs/app.log")
    .tagging(vec![("env", "prod"), ("retention", "30d")])
    .await?;

// 2. 从 metadata 读回标签
let meta = op.stat("logs/app.log").await?;
let tags = meta.tagging(); // Option<HashMap<String, String>>

// 3. 配置一条按前缀 AND 标签过滤的桶生命周期
use opendal::raw::lifecycle::{LifecycleConfig, LifecycleRule, Filter, Expiration};

let cfg = LifecycleConfig::new().rule(
    LifecycleRule::new("expire-temp")
        .status(true)
        .filter(Filter::and().prefix("temp/").tag("env", "prod"))
        .expiration(Expiration::after_days(7)),
);

op.set_lifecycle(&cfg)?;          // 替换桶的完整配置
let cfg = op.get_lifecycle()?;     // 读回
op.delete_lifecycle()?;            // 删除所有规则
```

用户把 tagging 与 lifecycle 视为一个工作流：「现在打标签，以后过期」。两者都是位于既有数据平面 `Operator` API 之旁的管理平面操作，且在不支持的服务上优雅降级为 `Unsupported`。

# 技术细节说明

## 标签（Tagging）

- `core/core/src/raw/ops.rs`：在 `OpWrite` 加 `tags: Option<HashMap<String, String>>`（镜像已有的 `user_metadata` 字段）。
- `core/core/src/types/capability.rs`：加 `write_with_tagging: bool`。能表达对象标签的服务置 `true`（S3、OSS、COS、OBS、GCS-经-metadata、Azure、B2、TOS），其余留 `false`。
- `core/core/src/types/metadata.rs`：加 `tagging: Option<HashMap<String, String>>`，使 `stat`/`list` 可返回标签（在厂商支持时用 `x-amz-tagging-count` 等回填）。
- `Operator` builder：在 `operator_futures.rs` / `options.rs` 里 `write_with_user_metadata` 旁边加 `write_with_tagging(...)`。
- S3 后端（`core/services/s3/src/core.rs`，两处请求构造约 439 与 989 行）：把标签序列化为 `x-amz-tagging: k1=v1&k2=v2`，且**键值都要 URL 编码**（注意：`user_metadata` 用的是 `x-amz-meta-` 且**不**编码，tagging 不同）。对分片上传，在 `CreateMultipartUpload` 上设置 tagging。

## 生命周期（Lifecycle）

生命周期是**桶级、整配置** API（S3 及所有兼容厂商在 `Put` 时整体替换配置）。因此它**不是** per-operation 的能力开关，而是 `raw::Accessor` 上的三个新方法：

```rust
async fn set_lifecycle(&self, cfg: &LifecycleConfig) -> Result<()>;
async fn get_lifecycle(&self) -> Result<LifecycleConfig>;
async fn delete_lifecycle(&self) -> Result<()>;
```

默认实现返回 `Error::new(ErrorKind::Unsupported, ...)`，使现存约 60 个服务无需改动即可编译。

新类型（建议放在 `core/core/src/raw/lifecycle.rs`）：

```rust
pub struct LifecycleConfig { pub rules: Vec<LifecycleRule> }

pub struct LifecycleRule {
    pub id: String,
    pub status: bool,                       // 是否启用？
    pub filter: Filter,
    pub transition: Option<Transition>,                 // 当前版本 -> 存储类
    pub expiration: Option<Expiration>,                 // 当前版本删除
    pub noncurrent_version_transition: Option<Transition>,
    pub noncurrent_version_expiration: Option<NoncurrentVersionExpiration>,
    pub abort_incomplete_multipart_upload: Option<AbortMultipart>,
}

pub enum Filter {
    Prefix(String),
    Tag { key: String, value: String },
    SizeRange { greater_than: Option<u64>, less_than: Option<u64> },
    And(Vec<Filter>),                      // 逻辑 AND；至多一个 Prefix
}

pub struct Transition { pub days: u64, pub storage_class: String }
pub struct Expiration { pub days: Option<u64>, pub date: Option<DateTime>, pub expired_object_delete_marker: bool }
pub struct NoncurrentVersionExpiration { pub noncurrent_days: u64, pub newer_noncurrent_versions: Option<u64> }
pub struct AbortMultipart { pub days_after_initiation: u64 }
```

`Operator` 暴露 `set_lifecycle` / `get_lifecycle` / `delete_lifecycle`（由一个 `BucketLifecycle` 能力门控，或直接由 `Accessor` 默认返回 `Unsupported`）。

## 跨厂商映射（各后端实现什么）

| 服务 | write_with_tagging | lifecycle | 支持的过滤维度 |
|---|---|---|---|
| s3 | 是（`x-amz-tagging`） | 是 | 前缀 + 标签 + 大小（`And`） |
| oss / cos / obs / tos / b2 | 是 | 是（S3 兼容） | 前缀 + 标签 + 大小 |
| gcs | 经 metadata labels | 是 | 前缀/后缀 + 年龄/customTime/大小——**无标签过滤** |
| azure (blob/dls) | 是（`x-ms-tags`） | 是 | 前缀 + 访问/修改时间——**无标签/大小过滤** |
| swift | 否 | **否**（仅 per-object `X-Delete-At/After` 过期） | 无 |
| fs / webdav / kv | 否 | 否 | 无 |

所有后端都认同的**公共交集**是：`prefix` 过滤 + `expiration`/`transition` 动作。`tag` 和 `size` 过滤是*可选扩展*，必须能力门控，在不支持的后端上静默 no-op（或报错）。

# 缺点

- **管理平面扩张**。OpenDAL 的 `Operator` 刻意是对象粒度的；lifecycle 是桶粒度的。加入桶级配置会拓宽表面积，可能引发对其它桶设置（CORS、日志、复制）的诉求。
- **跨厂商语义漂移**。生命周期的 `tag`/`size` 过滤并非通用（GCS、Azure 缺）；`set_lifecycle` 整体替换配置可能覆盖带外设置的规则。跨云迁移的用户可能观察到静默的不同行为。
- **维护成本**。每个想要一等支持的新后端都要实现映射，否则回退到 `Unsupported`。

# 理由与替代方案

- **为什么是一份 RFC？** 因为动机会景是「打标签以驱动生命周期」。只提 tagging 的 RFC 会让 lifecycle 的 `tag` 过滤无法表达，需要后续再补；只提 lifecycle 的 RFC 则没有途径去打它的规则所匹配的标签。
- **替代：S3-only 的 `set_lifecycle` / `write_with_tagging`**。对 upstream 拒绝——OpenDAL 的价值是统一性；S3-only API 帮不到 OSS/COS/Azure 用户，且与 `#4075` 的通用意图矛盾。（私有 fork 内仍可如此。）
- **替代：经厂商 SDK / `raw::Accessor` 绕过**。今天可行，但违背 OpenDAL 初衷，且每个用户重复造轮子。
- **替代：新建 `Bucket` 类型而非在 `Operator` 上加方法**。考虑过；`Bucket` 概念长期更干净，但是更大的抽象改动。本 RFC 为最小侵入把方法放在 `Operator` 上，并把 `Bucket` 列为未来可能。

# 先验（Prior art）

- AWS S3 `LifecycleRuleFilter` / `PutBucketLifecycleConfiguration`（filter = `Prefix | Tag | ObjectSizeGreaterThan | ObjectSizeLessThan | And`；动作 = Transition/Expiration/NoncurrentVersion*/AbortIncompleteMultipartUpload）。
- 阿里云 OSS、腾讯云 COS、华为云 OBS、火山引擎 TOS、Backblaze B2：S3 兼容的生命周期 + 标签。
- GCS Object Lifecycle Management（按前缀/后缀/年龄/customTime/大小过滤；无标签过滤）与对象 metadata labels 作为标签类比。
- Azure Blob lifecycle policies（分层 + 删除；按前缀 + 访问/修改时间过滤；无标签/大小）与 Blob Index Tags。
- OpenStack Swift：仅对象级 `X-Delete-At` / `X-Delete-After`——无桶规则引擎、无标签。
- 上游 `apache/opendal#4075`（停滞的「file tags」issue）与 `apache/opendal#4975`（assume-role *会话* 标签——与对象标签无关）。

# 未决问题

1. **通用 vs 对象标签**。tagging 应是 `#4075` 的通用「file tags」（也能用于 `fs` 的 xattr），还是特指 S3 对象标签族？本 RFC 定位为对象存储；解决 `#4075` 可能将其拓宽。
2. **GCS 标签**。映射到 metadata labels（丢失专用标签 API 与基于标签的生命周期过滤），还是声明 GCS `write_with_tagging` 不支持？需 maintainer 意见。
3. **生命周期的位置**。放在 `Operator` 上的方法（本 RFC）还是未来的 `Bucket` 类型。
4. **过滤器能力门控**。`tag`/`size` 过滤应是公共 `Filter` enum 的一部分（在不支持后端报错）还是藏在 per-service 能力开关后？
5. **整配置替换语义**。如何保护用户不被覆盖带外规则（例如在文档中要求读-改-写告警）。

# 未来可能

- 把三个 lifecycle 方法提升为专门的 `Bucket` 抽象。
- 一旦 `#4075` 解决，把 tagging 扩展到 `fs`（xattr）与 `webdav`（PROPFIND），统一概念。
- 类似 Inventory / Storage Lens 的生命周期动作可观测钩子。
- 为 `tag`/`size` 生命周期过滤加 per-service 能力开关，使调用方在发出规则前能探测支持度。

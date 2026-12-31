# 安全报告

如果打开工程、导入素材或使用助手时可能泄露凭据、越权读取文件、覆盖未授权的内容或执行意外命令，请勿在公开 Issue、PR 或评论里发布细节。

## 私下联系维护者

请使用 GitHub 的[私密漏洞报告](https://github.com/ntygod/frameweft-studio/security/advisories/new)，或从仓库的 Security 页面选 **Report a vulnerability**。如看不到入口，请先登录 GitHub。仍无法提交时，只请求联系维护者，不附漏洞细节。

请先用合成素材和虚构路径重现，删掉密钥、私有服务地址、账号信息、原片和未获授权的文字。

请尽量提供以下信息。

- 受影响的版本或提交号、Windows 版本、构建来源，以及入口（桌面、`fw`、MCP、助手或客户端）。
- 原本允许访问的工程、帧范围、目录和服务，以及实际越过的边界。
- 最少的复现步骤、可观察到的影响和已知的临时规避方法。如有多个受影响版本，请列出差异。

项目仍在开发。请注明旧版本是否也受影响，便于在当前 `main` 上复查。修复和披露时间可在私密报告中协调。

## 分享工程前

`.fw`、`.fwp`、`.fwsteps` 和检查结果可能含有本机路径、字幕、图像和素材引用。请用副本复现，逐项检查后再分享。不要附上整个用户数据目录、崩溃转储、服务配置或真实凭据。普通画面质量和兼容性问题可按[贡献指南](CONTRIBUTING.md)公开反馈。

## Private security reports

Use [GitHub private vulnerability reporting](https://github.com/ntygod/frameweft-studio/security/advisories/new). Keep details out of public issues and pull requests. If the form is unavailable, request a private contact without describing the vulnerability.

We investigate the current development branch, `main`. Include the commit or build, affected entry point, expected access boundary, observed impact and minimal steps using synthetic media. Remove tokens, local paths, transcripts and private footage. Coordinate disclosure in the private report.

# .github/

GitHub 协作配置。

- `workflows/`：CI、镜像发布、Issue 自动关闭。
- `ISSUE_TEMPLATE/`：Bug 与功能请求模板。
- `pull_request_template.md`：PR 检查清单。

提交信息含 `[skip ci]` 时 CI 会跳过（发布工作流不受影响）。修改工作流后先在 PR 中验证 YAML 语法与权限。

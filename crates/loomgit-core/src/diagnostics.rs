use regex::Regex;
use serde_json::{json, Value};
use std::sync::LazyLock;

pub fn sanitize(input: &str) -> String {
    static FILTERS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
        [
        (r"(?i)((?:https?|ssh)://)[^\s/@]+@", "${1}<redacted>@"),
        (r#"(?i)((?:https?|ssh)://[^\s?#]+)[?#][^\s'"]+"#, "${1}?<redacted>"),
        (r"(?i)(authorization:\s*(?:basic|bearer)\s+)[a-z0-9+/=._~-]+", "${1}<redacted>"),
        (r"(?i)\b(?:gh[pousr]_[a-z0-9_]{20,}|github_pat_[a-z0-9_]{20,}|glpat-[a-z0-9_-]{16,})\b", "<redacted>"),
    ].into_iter().map(|(r,s)|(Regex::new(r).unwrap(),s)).collect()
    });
    let mut text = input.to_owned();
    for (regex, replacement) in FILTERS.iter() {
        text = regex.replace_all(&text, *replacement).into_owned();
    }
    text.trim().chars().take(2400).collect()
}

pub fn failure(error: &str) -> Value {
    static RULES: LazyLock<Vec<(Regex, Value)>> = LazyLock::new(|| {
        vec![
        (Regex::new(r"(?i)authentication failed|permission denied \(publickey\)|could not read username|returned error: (?:401|403)|invalid username or token").unwrap(), json!({"code":"AUTH_FAILED","title":"远程认证没有通过","summary":"远程拒绝了当前凭据。检查执行记录，确认组合中已经完成的本地步骤。","causes":["令牌已过期或缺少仓库权限","SSH 密钥或单点登录授权尚未配置"],"suggestions":[{"label":"核对远程访问","detail":"检查仓库权限、系统凭据管理器和 SSH 设置。"}]})),
        (Regex::new(r"(?i)non-fast-forward|fetch first|stale info|not possible to fast-forward|divergent branches").unwrap(), json!({"code":"REMOTE_DIVERGED","title":"分支无法快进或租约已变化","summary":"先获取远程提交并比较差异，再选择合并、变基或更新租约。","causes":["远程分支新增了本地没有的提交","本地和上游历史已分叉","远程提交已离开核对时的租约位置"],"suggestions":[{"label":"获取远程引用","detail":"更新远程跟踪分支，再检查提交图。","operation":"fetch"},{"label":"核对合并目标","detail":"为共享分支准备合并组合。","operation":"merge"}]})),
        (Regex::new(r"(?i)\bconflict\b|automatic merge failed|could not apply|unmerged|未合并文件|进行中的操作").unwrap(), json!({"code":"MERGE_CONFLICT","title":"仓库有等待处理的冲突或操作","summary":"Git 已停在当前状态。查看变更文件和恢复记录，再处理冲突或恢复执行前状态。","causes":["同一文件的改动无法自动整合","先前的合并、变基或摘取尚未完成"],"suggestions":[{"label":"核对恢复记录","detail":"如果本次操作由织仓启动，可从对应记录尝试回滚。"}]})),
        (Regex::new(r"(?i)local changes|would be overwritten|unstaged changes|被 Git 忽略的路径|子模块有未提交").unwrap(), json!({"code":"DIRTY_WORKTREE","title":"当前改动挡住了 Git 操作","summary":"核对 Git 输出列出的文件，再决定提交、暂存或移走相关文件。","causes":["目标版本会覆盖本地文件","父仓库的保护快照无法保存子模块内部改动"],"suggestions":[{"label":"核对后暂存工作现场","detail":"暂存当前仓库的已跟踪和未跟踪改动。","operation":"stash"}]})),
        (Regex::new(r"(?i)nothing to commit|no changes added to commit").unwrap(), json!({"code":"EMPTY_COMMIT","title":"当前没有可提交的差异","summary":"所选提交范围为空。返回工作台检查暂存区与工作区。","causes":["没有暂存文件","所选文件与当前提交内容相同"],"suggestions":[]})),
        (Regex::new(r"(?i)not a git repository|does not appear to be a git repository|must be run in a work tree").unwrap(), json!({"code":"NOT_REPOSITORY","title":"所选目录没有 Git 工作区","summary":"请选择带工作区的 Git 仓库目录或其中的子目录。","causes":["选中了仓库外的目录或裸仓库"],"suggestions":[]})),
        (Regex::new(r"(?i)could not resolve host|connection timed out|network is unreachable|ssl certificate|connection reset|操作超时").unwrap(), json!({"code":"NETWORK_FAILURE","title":"Git 连接失败或操作超时","summary":"检查网络、代理和证书，并刷新仓库确认操作进度。","causes":["远程不可达或证书校验失败","Git 子进程在时限内未结束"],"suggestions":[]})),
        (Regex::new(r"(?i)detached head|not currently on a branch|推送需要当前检出分支").unwrap(), json!({"code":"DETACHED_HEAD","title":"推送需要检出本地分支","summary":"切换到已有分支，或从当前提交建立分支后再发布。","causes":["当前检出的是提交、标签或远程跟踪引用"],"suggestions":[{"label":"创建分支","detail":"保留当前提交并切换到新分支。","operation":"branch"}]})),
        (Regex::new(r"(?i)please tell me who you are|author identity unknown|committer identity unknown").unwrap(), json!({"code":"MISSING_IDENTITY","title":"Git 缺少提交者身份","summary":"在仓库中设置 Git 的 user.name 和 user.email，再重试。","causes":["当前 Git 环境没有可用的提交者姓名或邮箱"],"suggestions":[]})),
    ]
    });
    let evidence = sanitize(error);
    let mut diagnosis = RULES.iter().find(|(r,_)|r.is_match(&evidence)).map(|(_,v)|v.clone())
        .unwrap_or_else(||json!({"code":"GIT_OPERATION_FAILED","title":"Git 操作未完成","summary":evidence.lines().next().unwrap_or("Git 未提供错误详情。"),"causes":[],"suggestions":[]}));
    diagnosis["evidence"] = json!(evidence);
    json!({"ok":false,"message":diagnosis["title"],"diagnosis":diagnosis})
}

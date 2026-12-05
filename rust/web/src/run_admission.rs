pub(crate) fn queue_admission_error(
    closing: bool,
    active: usize,
    waiting: usize,
    owner_count: u32,
    queue_limit: u32,
    owner_limit: u32,
) -> Option<String> {
    if closing {
        return Some("服务正在停止，请稍后重试。".into());
    }
    if active + waiting >= queue_limit as usize {
        return Some(format!(
            "运行队列已满：{active} 个任务正在运行，{waiting} 个在排队。草稿已保留，请等几分钟后再提交。"
        ));
    }
    if owner_count >= owner_limit {
        return Some(format!(
            "已达到 {owner_limit} 条运行记录的上限。请先下载需要的档案，删除已结束的记录后重试。"
        ));
    }
    None
}

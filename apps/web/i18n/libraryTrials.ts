/** Isolated mathematics trial errors; compiler diagnostics keep their original text. */
export const libraryTrials: Record<string, string> = {
  '成果试用请求格式无效。': 'Invalid Library trial request.',
  '请先登录后试用数学成果。': 'Sign in to try a mathematics release.',
  '这个成果版本已经撤回，请选择其他版本。': 'This release was withdrawn. Choose another version.',
  '只有已发布的数学成果可以在目标中试用。': 'Only published mathematics releases can be tried on a goal.',
  '成果版本的固定身份已改变，请重新选择。': 'The fixed release identity has changed. Select the release again.',
  '只有有候选证明权限的项目成员可以试用任务。':
    'Only project members with proof submission permission can try a release on a task.',
  '研究不存在或不可访问。': 'This research run does not exist or is not accessible.',
  '目标任务已改变，请重新选择当前任务。': 'The goal task has changed. Select a current task.',
  '当前任务尚未保存可试用的精确源码，请稍后刷新。':
    'The exact source for this task has not been saved yet. Refresh shortly.',
  '任务源码与当前证明环境记录不一致，请刷新目标后重新准备。':
    'The task source does not match the current proof environment record. Refresh the goal and prepare again.',
  '任务的精确目标声明不可用；请选择保存了目标定理源码的任务。':
    'The exact goal declaration is unavailable. Choose a task with saved theorem source.',
  '这个任务与成果使用不同的证明环境。': 'This task and release use different proof environments.',
  '任务版本或源码提交已经改变，请刷新目标并重新准备候选。':
    'The task version or source commit has changed. Refresh goals and prepare a new candidate.',
  '任务与成果的证明环境不一致。': 'The task and release proof environments do not match.',
  '请求 ID 已用于另一份试用候选。': 'This request ID belongs to another trial candidate.',
  '所选声明不在这个固定成果版本中。': 'The selected declaration is not part of this fixed release.',
  '成果与任务的固定库存在模块冲突：{0}': 'The release conflicts with a frozen task library module: {0}',
  '这个成果需要当前独立检查环境尚未提供的外部源码。':
    'This release needs external source that the isolated check environment does not provide.',
  '成果与现有数学库无法组成一致的检查环境。':
    'The release and existing libraries cannot form a consistent check environment.',
  '这个目标使用方程式声明，请从完整源码候选入口检查。':
    'This goal uses an equation-style declaration. Use the complete-source candidate workflow.',
  '请只填写目标的证明体，不要添加、删除或重写其他声明。':
    'Enter only the goal proof body. Keep all other declarations unchanged.',
  '当前引理任务缺少固定的完整类型，请刷新后重新选择。':
    'This lemma task has no fixed complete type. Refresh and select it again.',
  '试用候选不存在或不属于当前账号。': 'This trial candidate does not exist or belongs to another account.',
  '确认的候选与已准备内容不一致，请重新审阅。':
    'The confirmed candidate differs from the prepared draft. Review it again.',
  '当前服务暂不提供独立候选检查。': 'Independent candidate checks are currently unavailable.',
  '检查服务正在停止，请稍后重试。': 'The check service is stopping. Try again shortly.',
  '独立检查未完成，候选已保留；可以重新确认后重试。':
    'The independent check did not finish. Your candidate is saved; confirm it again to retry.',
  '本次试用检查超时。': 'This trial check timed out.',
  '候选未通过目标声明及其证明依赖的独立检查。':
    'The candidate did not pass the independent check of the goal declaration and its proof dependencies.',
  '此试用操作不支持该请求方式。': 'This trial operation does not support that request method.',
};

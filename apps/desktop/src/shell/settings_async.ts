// V4-21/任务1 · 设置页异步状态加载的请求代次守卫。
// 打开或重开设置、离页释放时作废全部在途结果；晚到的响应只有仍属当前代次
// 才允许应用，避免切库、重开或离页后的旧预览、旧用量覆盖新上下文。
// 同一轮允许并发多项加载（预览、用量、状态各自挂起），归属只按代次判断。

export type Settled<T> = { current: true; value: T } | { current: false };

export interface SettingsLoader {
  /** 新一轮加载：作废此前全部在途请求，返回本轮代次。 */
  begin: () => number;
  /** 发起一次加载；返回是否仍属当前代次与实际结果。 */
  run: <T>(job: () => Promise<T>) => Promise<Settled<T>>;
  /** 显式作废：离页释放或上下文切换时调用，此后全部在途结果作废。 */
  invalidate: () => void;
  /** 当前代次（测试与诊断用）。 */
  generation: () => number;
  /** 当前代次是否仍然有效（begin 后有效，invalidate 后无效）。 */
  generationValid: () => boolean;
}

export function createSettingsLoader(): SettingsLoader {
  let generation = 0;
  let invalidated = true;
  return {
    begin() {
      generation += 1;
      invalidated = false;
      return generation;
    },
    async run(job) {
      const at = generation;
      try {
        const value = await job();
        return at === generation ? { current: true, value } : { current: false };
      } catch (error) {
        // 过期请求的失败同样不得打扰当前上下文；仅当仍属当前代次才向上抛。
        if (at !== generation) return { current: false };
        throw error;
      }
    },
    invalidate() {
      generation += 1;
      invalidated = true;
    },
    generation: () => generation,
    generationValid: () => !invalidated,
  };
}

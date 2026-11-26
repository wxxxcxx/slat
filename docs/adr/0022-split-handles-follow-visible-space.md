# Split Handle 是 Visible Space 的附属呈现

Split Handle 从 Window Chain 与 Slot Profile 派生，但它的生命周期属于某个 Space，而不是 daemon 的全局浮层。一个 Known Space 只有作为 Visible Space 时才呈现自己的把手；切走后窗口隐藏并保留复用，切回时按该 Space 原有的 Chain、Profile 与几何恢复。活动拖动同时绑定具体 Space，Space 离开 Visible Space 即中止手势，不把 pointer tracking、cursor 或 Gate 状态带到另一个 Space。

这里的附属关系不是又一份持久状态：把手不进入 Window Chain、Floating Layer、Focus Owner、Layout Memory 或 Dirty Mark。可见性只由 Visible Space 集合、owner display 与可调 Split 边界派生，不读取 Focus Owner。多个 Visible Space 可以同时拥有各自把手；同一 Space 在重复显示时只使用其唯一 owner display。owner display 的解析对所有消费者一致：当前 Space 的活动显示器优先，否则取显示器列表中第一块当前显示该 Space 的屏；只有库存列出、并非当前显示的屏不拥有该 Space，因此不会产生可呈现或可命中、却与另一套几何并存的第二套把手。

选择 per-Space overlay 而不是全局 `canJoinAllSpaces` 窗口，是为了让窗口自身的 Space collection affinity 与引擎的 Known Space 状态一致，避免切 Space 闪现或错位，也允许切回时复用而不是重建。选择取消手势而非引入手势事务日志，是因为比例在拖动期间已经作为 Slot Profile 的实时预览生效；切换 Space 只停止后续指针输入，不回滚已经生效的比例，也不恢复旧手势。

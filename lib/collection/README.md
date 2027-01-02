# collection

`import collection;` 导入泛型容器、比较器、列表算法和映射工具。现有的 `List`、`Set`、`Map` 仍可直接使用。也可单独导入 `collection.structures`、`collection.algorithms` 或 `collection.mapping`。

```candle
import collection;

int main() {
    PriorityQueue<int> jobs = PriorityQueue<int>(ListOrder.integers);
    jobs.enqueue(8);
    jobs.enqueue(3);
    print(jobs.dequeue()); // 3

    List<int> data = [4, 2, 2, 1];
    List<int> ordered = ListOps<int>.sorted(data, ListOrder.integers);
    print(ListOps<int>.binarySearch(ordered, 2, ListOrder.integers)); // 1
    print(ListOps<int>.windows(data, 3).length);                    // 2
    print(ListOps<int>.frequencies(data)[2]);                       // 2
    return 0;
}
```

## 容器

| 类型 | 主要操作 | 顺序和代价 |
|---|---|---|
| `Deque<T>` | `addFirst`、`addLast`、`addAll`、`first`、`last`、`removeFirst`、`removeLast`、`at` | 环形缓冲区，两端增删均摊 O(1)，索引读取 O(1) |
| `Queue<T>` | `enqueue`、`enqueueAll`、`peek`、`dequeue` | 先进先出 |
| `Stack<T>` | `push`、`pushAll`、`peek`、`pop` | 后进先出 |
| `PriorityQueue<T>(compare)` | `enqueue`、`peek`、`dequeue` | 二叉堆，查看 O(1)，增删 O(log n)，同优先级按入队顺序取出 |

四种容器都有 `length()`、`isEmpty()`、`clear()` 和 `toList()`。快照按取出顺序浅拷贝，原容器保持不变。空容器取值抛出 `StateError`，双端队列索引越界抛出 `RangeError`。不要在比较器中改动容器或优先级。多个并行任务共享可变容器时需要自行同步。

## ListOps<T>

- `sorted` 返回稳定排序的副本。`sortedDistinct` 保留每组等值元素中最早出现的一项。`isSorted` 检查相邻元素。
- `lowerBound`、`upperBound` 和 `binarySearch` 要求输入已按同一比较器排序，分别返回首个不小于、首个大于和首个等值位置。未命中时前两者可返回列表长度，最后一个返回 -1。
- `mergeSorted` 保留重复项。`unionSorted`、`intersectionSorted`、`differenceSorted` 和 `symmetricDifferenceSorted` 对两个有序列表进行去重的集合运算。
- `chunked` 保留末尾短块。`windows(values, size, step: 1, partial: false)` 默认仅取完整窗口，大小和步长必须为正数。窗口拥有独立的列表存储。
- `flatten` 展开一层，`partition` 依次返回匹配和其余两组，`frequencies` 按元素计数。

比较器为 `int Function(T, T)`，返回负数表示左项排在前面。可传 `ListOrder.integers`、`ListOrder.doubles`、`ListOrder.text` 或自定义函数。浮点比较将 NaN 放在末尾，文本比较按 Unicode 标量排序，区分大小写。

`ListOrder` 的三个成员是函数值。当前编译器会把 `ListOrder.integers(a, b)` 当成静态方法调用。需要单独比较两个数时，先写 `int Function(int, int) compare = ListOrder.integers;`，再调用 `compare(a, b)`。

## MapOps<K, V>

```candle
import collection;

int wordLength(String word) => word.length;

int main() {
    List<String> words = ["one", "two", "four"];
    Map<int, List<String>> groups = MapOps<int, String>.groupBy(words, wordLength);
    Map<int, int> counts = MapOps<int, String>.countBy(words, wordLength);
    print(groups[3].joinWith(", ")); // one, two
    print(counts[3]);               // 2
    return 0;
}
```

`K` 是键类型，`V` 是输入元素类型。分组保留组内顺序，映射的键顺序没有保证。`indexBy` 同键保留最后一项，`distinctBy` 按输入顺序保留每个键的首项。`getOrDefault` 只读，`getOrPut` 在键不存在时调用工厂并插入。`where` 和 `merge` 返回新映射，合并时同键取右侧值。

[文件队列示例](examples/file_queue.candle) 演示怎样组合优先队列、分块、按 MIME 类型计数和 URL 解析。可在 SDK 根目录执行下列命令。

```text
candle run lib/collection/examples/file_queue.candle
candle run lib/collection/tests/structures.candle
candle run lib/collection/tests/algorithms.candle
candle run lib/collection/tests/mapping.candle
```

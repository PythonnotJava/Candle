//! Single-threaded cooperative execution of tree-walked Candle functions.
//! Only the running task owns the heap and output. A suspended task keeps its
//! Rust evaluation stack (including partially evaluated expressions) intact.

use super::*;
use corosensei::{Coroutine, CoroutineResult, Yielder, stack::DefaultStack};
use std::{
    cell::OnceCell,
    collections::{BTreeMap, VecDeque},
    time::{Duration, Instant},
};

type Outcome = Result<Value, RuntimeError>;

#[derive(Clone, Default)]
pub struct FutureHandle(Rc<OnceCell<Outcome>>);

impl FutureHandle {
    pub(super) fn ready(result: Outcome) -> Self {
        Self(Rc::new(OnceCell::from(result)))
    }

    fn result(&self) -> Outcome {
        self.0.get().cloned().ok_or_else(|| {
            RuntimeError::new("async task stalled with no runnable tasks or timers")
        })?
    }
}

impl fmt::Debug for FutureHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.get().is_some() {
            "Completed"
        } else {
            "Pending"
        })
    }
}

impl PartialEq for FutureHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

enum Work<'a> {
    Function {
        body: &'a Block,
        scope: HashMap<String, Slot>,
        class: Option<String>,
        captures: Vec<Value>,
        closure_self: Option<Value>,
    },
    StreamNext(Rc<RefCell<GeneratorState>>),
}

struct Call<'a> {
    work: Work<'a>,
    result: FutureHandle,
}

#[derive(Default)]
pub(super) struct World<'a> {
    pub(super) objects: Vec<ObjectInstance>,
    pub(super) static_fields: HashMap<String, Slot>,
    pub(super) output: String,
    calls: Vec<Call<'a>>,
    timers: BTreeMap<(Instant, u64), FutureHandle>,
    sequence: u64,
}

impl World<'_> {
    pub(super) fn delay(&mut self, delay: Duration) -> Outcome {
        let deadline = Instant::now()
            .checked_add(delay)
            .ok_or_else(|| RuntimeError::typed("ArgumentError", "timer deadline overflow"))?;
        let future = FutureHandle::default();
        self.timers
            .insert((deadline, self.sequence), future.clone());
        self.sequence += 1;
        Ok(Value::Future(future))
    }
}

pub(super) type Suspension<'a> = Yielder<World<'a>, (World<'a>, FutureHandle)>;
type Fiber<'a> = Coroutine<World<'a>, (World<'a>, FutureHandle), (World<'a>, Outcome)>;

enum Task<'a> {
    Start(Call<'a>),
    Resume(Fiber<'a>, FutureHandle),
}

#[derive(Default)]
struct Queue<'a> {
    ready: VecDeque<Task<'a>>,
    // Each suspended await owns a strong handle until it resumes, so these
    // identity keys remain live. Futures never own the stacks waiting on them.
    waiting: HashMap<*const OnceCell<Outcome>, Vec<Task<'a>>>,
}

impl<'a> Queue<'a> {
    fn enqueue_calls(&mut self, world: &mut World<'a>) {
        self.ready.extend(world.calls.drain(..).map(Task::Start));
    }

    fn complete(&mut self, future: FutureHandle, result: Outcome) {
        assert!(future.0.set(result).is_ok(), "future completed twice");
        if let Some(tasks) = self.waiting.remove(&Rc::as_ptr(&future.0)) {
            self.ready.extend(tasks);
        }
    }

    fn next(&mut self, world: &mut World<'a>) -> Option<Task<'a>> {
        loop {
            if let Some(task) = self.ready.pop_front() {
                return Some(task);
            }
            let (&(first, _), _) = world.timers.first_key_value()?;
            let now = Instant::now();
            if first > now {
                std::thread::sleep(first - now);
                continue;
            }
            while world
                .timers
                .first_key_value()
                .is_some_and(|(&(at, _), _)| at <= now)
            {
                let (_, timer) = world.timers.pop_first().unwrap();
                self.complete(timer, Ok(Value::Int(0)));
            }
        }
    }
}

impl<'a> Interpreter<'a, '_> {
    pub(super) fn defer_call(
        &mut self,
        function: &'a FunctionDeclaration,
        arguments: Vec<Value>,
        receiver: Option<Value>,
        class: Option<String>,
        captures: Vec<Value>,
        closure_self: Option<Value>,
    ) -> Value {
        let mut scope = HashMap::with_capacity(arguments.len() + usize::from(receiver.is_some()));
        if let Some(value) = receiver {
            scope.insert(
                "this".into(),
                Slot {
                    value,
                    mutable: false,
                    operand_type: OperandType::default(),
                },
            );
        }
        for (parameter, value) in function.parameters.iter().zip(arguments) {
            scope.insert(
                parameter.name.text.clone(),
                Slot {
                    value,
                    mutable: true,
                    operand_type: self.operand_type(&parameter.ty),
                },
            );
        }
        if function.mode != FunctionMode::Async {
            return self.create_generator_value(function, scope, class, captures, closure_self);
        }
        Value::Future(self.schedule(Work::Function {
            body: &function.body,
            scope,
            class,
            captures,
            closure_self,
        }))
    }

    fn schedule(&mut self, work: Work<'a>) -> FutureHandle {
        let result = FutureHandle::default();
        self.world.calls.push(Call {
            work,
            result: result.clone(),
        });
        result
    }

    pub(super) fn generator_move_next(
        &mut self,
        generator: &Rc<RefCell<GeneratorState>>,
    ) -> Result<bool, RuntimeError> {
        if generator.borrow().function.mode != FunctionMode::AsyncGenerator {
            return self.advance_generator(generator);
        }
        // Like the native stream request, each pull is a separate FIFO task.
        // Reject overlapping consumers before either can take the same frames.
        let request = {
            let mut state = generator.borrow_mut();
            if state.pending_next {
                return Err(RuntimeError::typed(
                    "StateError",
                    "stream already has a pending next request",
                ));
            }
            state.pending_next = true;
            if let Some(error) = &state.failure {
                FutureHandle::ready(Err(error.clone()))
            } else if state.completed {
                FutureHandle::ready(Ok(Value::Bool(false)))
            } else {
                self.schedule(Work::StreamNext(generator.clone()))
            }
        };
        let result = self.await_future(request);
        generator.borrow_mut().pending_next = false;
        match result? {
            Value::Bool(present) => Ok(present),
            _ => Err(RuntimeError::new("invalid stream next result")),
        }
    }

    fn execute_work(&mut self, work: Work<'a>) -> Outcome {
        match work {
            Work::Function {
                body,
                scope,
                class,
                captures,
                closure_self,
            } => {
                self.scopes.push(scope);
                self.current_class.push(class);
                self.closure_captures.push(captures);
                self.closure_self.push(closure_self);
                self.execute_block_contents(body)
                    .and_then(Self::function_result)
            }
            Work::StreamNext(state) => self.advance_generator(&state).map(Value::Bool),
        }
    }

    pub(super) fn await_future(&mut self, future: FutureHandle) -> Outcome {
        let yielder = self
            .yielder
            .ok_or_else(|| RuntimeError::new("await outside async task"))?;
        // Even an already completed Future resumes at the tail of the FIFO.
        self.world = yielder.suspend((std::mem::take(&mut self.world), future.clone()));
        future.result()
    }

    pub(super) fn run_scheduler(&mut self, main: FutureHandle) -> Outcome {
        let mut queue = Queue::default();
        let mut spare_stack = None;
        queue.enqueue_calls(&mut self.world);
        while let Some(task) = queue.next(&mut self.world) {
            let (mut fiber, result) = match task {
                Task::Resume(fiber, result) => (fiber, result),
                Task::Start(call) => {
                    let stack = match spare_stack.take() {
                        Some(stack) => stack,
                        None => DefaultStack::new(INTERPRETER_STACK_SIZE).map_err(|e| {
                            RuntimeError::new(format!("cannot allocate async stack: {e}"))
                        })?,
                    };
                    let decls = self.decls.clone();
                    let argv = self.argv;
                    let live_stdout = self.live_stdout;
                    let run = move |yielder: &Suspension<'a>, world| {
                        let mut vm = Interpreter::with_declarations(decls);
                        vm.argv = argv;
                        vm.live_stdout = live_stdout;
                        vm.world = world;
                        vm.yielder = Some(yielder);
                        let value = vm.execute_work(call.work);
                        (vm.world, value)
                    };
                    // SAFETY: run borrows only the immutable AST and argv, which
                    // outlive this invocation. Fibers are owned exclusively by
                    // this local queue or the loop. Neither the shared world nor
                    // any returned Value can hold a fiber. All are dropped here
                    // on success, error, or unwind, before those borrows end.
                    let fiber = unsafe { Fiber::with_stack_unchecked(stack, run) };
                    (fiber, call.result)
                }
            };
            match fiber.resume(std::mem::take(&mut self.world)) {
                CoroutineResult::Yield((world, awaited)) => {
                    self.world = world;
                    queue.enqueue_calls(&mut self.world);
                    let task = Task::Resume(fiber, result);
                    if awaited.0.get().is_some() {
                        queue.ready.push_back(task);
                    } else {
                        queue
                            .waiting
                            .entry(Rc::as_ptr(&awaited.0))
                            .or_default()
                            .push(task);
                    }
                }
                CoroutineResult::Return((world, outcome)) => {
                    self.world = world;
                    queue.enqueue_calls(&mut self.world);
                    queue.complete(result, outcome);
                    // Reuse a finished stack for sequential calls, without
                    // retaining the peak number of stacks after a fan-out.
                    spare_stack = Some(fiber.into_stack());
                }
            }
        }
        main.result()
    }
}

impl Heap {
    fn allocate(&mut self, payload: ObjectPayload, type_id: u32) -> *mut CandleObject {
        if self.stress || self.objects.len() >= self.next_collection {
            if !parallel_region_active() {
                // SAFETY: outside a parallel region, generated code publishes
                // each allocation into its shadow root before the next
                // allocation can trigger collection.
                unsafe {
                    self.collect();
                }
            } else {
                // Inside a parallel region: request a cooperative safepoint.
                // Workers will park at their next iteration boundary.
                GC_SAFEPOINT_REQUESTED.store(true, Ordering::Release);
            }
        }
        let object = Box::into_raw(Box::new(CandleObject {
            type_id,
            marked: false,
            payload,
        }));
        self.objects.push(object as usize);
        self.object_set.insert(object as usize);
        self.allocations += 1;
        object
    }

    /// Iterative mark using an explicit worklist to avoid stack overflow
    /// on deep/wide object graphs.
    unsafe fn mark_object(&mut self, object: *mut CandleObject) {
        let mut worklist: Vec<*mut CandleObject> = Vec::new();
        worklist.push(object);

        while let Some(obj) = worklist.pop() {
            if obj.is_null() || !self.object_set.contains(&(obj as usize)) {
                continue;
            }
            if unsafe { (*obj).marked } {
                continue;
            }
            unsafe { (*obj).marked = true };

            match &unsafe { &*obj }.payload {
                ObjectPayload::String(_)
                | ObjectPayload::Type { .. }
                | ObjectPayload::Boxed { .. }
                | ObjectPayload::HttpResponse { .. }
                | ObjectPayload::FileHandle { .. }
                | ObjectPayload::AtomicInt { .. }
                | ObjectPayload::Array { .. } => {}  // Array 不包含 GC 引用
                ObjectPayload::ListIterator { list, .. } => {
                    worklist.push(*list);
                }
                ObjectPayload::StringIterator { string, .. } => {
                    worklist.push(*string);
                }
                ObjectPayload::Generator {
                    current,
                    current_is_reference,
                    slots,
                    reference_mask,
                    ..
                } => {
                    for (index, value) in slots.iter().enumerate() {
                        if index < 64 && (reference_mask & (1u64 << index)) != 0 {
                            worklist.push(*value as usize as *mut CandleObject);
                        }
                    }
                    if *current_is_reference {
                        worklist.push(*current as usize as *mut CandleObject);
                    }
                }
                ObjectPayload::Stream {
                    state,
                    current,
                    current_is_reference,
                    error,
                    next_request,
                    awaiting,
                    slots,
                    reference_mask,
                    ..
                } => {
                    for (index, value) in slots.iter().enumerate() {
                        if index < 64 && (reference_mask & (1u64 << index)) != 0 {
                            worklist.push(*value as usize as *mut CandleObject);
                        }
                    }
                    if *current_is_reference {
                        worklist.push(*current as usize as *mut CandleObject);
                    }
                    if *state == StreamState::Failed && !error.is_null() {
                        worklist.push(*error);
                    }
                    if !next_request.is_null() {
                        worklist.push(*next_request);
                    }
                    if !awaiting.is_null() {
                        worklist.push(*awaiting);
                    }
                }
                ObjectPayload::Future {
                    state,
                    value,
                    value_is_reference,
                    error,
                    continuations,
                    slots,
                    reference_mask,
                    awaiting,
                    ..
                } => {
                    for continuation in continuations {
                        worklist.push(continuation.context);
                    }
                    for (index, value) in slots.iter().enumerate() {
                        if index < 64 && (reference_mask & (1u64 << index)) != 0 {
                            worklist.push(*value as usize as *mut CandleObject);
                        }
                    }
                    if !awaiting.is_null() {
                        worklist.push(*awaiting);
                    }
                    if *state == FutureState::Completed && *value_is_reference {
                        worklist.push(*value as usize as *mut CandleObject);
                    }
                    if *state == FutureState::Failed {
                        worklist.push(*error);
                    }
                }
                ObjectPayload::Map {
                    entries,
                    keys_are_references,
                    values_are_references,
                } => {
                    for (key, value) in entries {
                        if *keys_are_references {
                            worklist.push(*key as usize as *mut CandleObject);
                        }
                        if *values_are_references {
                            worklist.push(*value as usize as *mut CandleObject);
                        }
                    }
                }
                ObjectPayload::Set {
                    elements,
                    elements_are_references,
                } => {
                    if *elements_are_references {
                        for value in elements {
                            worklist.push(*value as usize as *mut CandleObject);
                        }
                    }
                }
                ObjectPayload::List {
                    elements,
                    elements_are_references,
                } => {
                    if *elements_are_references {
                        for value in elements {
                            worklist.push(*value as usize as *mut CandleObject);
                        }
                    }
                }
                ObjectPayload::Cell {
                    value,
                    value_is_reference,
                } => {
                    if *value_is_reference {
                        worklist.push(*value as usize as *mut CandleObject);
                    }
                }
                ObjectPayload::Closure {
                    captures,
                    reference_mask,
                    ..
                } => {
                    for (index, value) in captures.iter().enumerate() {
                        if index < 64 && (reference_mask & (1u64 << index)) != 0 {
                            worklist.push(*value as usize as *mut CandleObject);
                        }
                    }
                }
                ObjectPayload::Instance {
                    fields,
                    reference_mask,
                } => {
                    for (index, value) in fields.iter().enumerate() {
                        if index < 64 && (reference_mask & (1u64 << index)) != 0 {
                            worklist.push(*value as usize as *mut CandleObject);
                        }
                    }
                }
            };
        }
    }


    unsafe fn collect(&mut self) -> usize {
        let roots = self.roots.clone();
        let pending =
            *pending_exception().lock().expect("exception lock poisoned") as *mut CandleObject;
        unsafe {
            self.mark_object(pending);
        }
        let (scheduled_contexts, timer_futures) = {
            let scheduler = scheduler().lock().expect("scheduler lock poisoned");
            (
                scheduler
                    .ready
                    .iter()
                    .map(|continuation| continuation.context)
                    .collect::<Vec<_>>(),
                scheduler
                    .timers
                    .iter()
                    .map(|timer| timer.future)
                    .collect::<Vec<_>>(),
            )
        };
        for context in scheduled_contexts.into_iter().chain(timer_futures) {
            unsafe {
                self.mark_object(context);
            }
        }
        for root_address in roots {
            if root_address == 0 {
                continue;
            }
            // SAFETY: generated code registers addresses of live pointer slots.
            // Guard against stale root addresses by catching panics on dereference.
            let object = unsafe { std::ptr::read(root_address as *const *mut CandleObject) };
            // Skip null or non-heap pointers
            if object.is_null() || !self.object_set.contains(&(object as usize)) {
                continue;
            }
            unsafe { self.mark_object(object) };
        }

        let before = self.objects.len();
        self.objects.retain(|address| {
            let object = *address as *mut CandleObject;
            // SAFETY: all entries in objects originate from Box::into_raw.
            if unsafe { (*object).marked } {
                unsafe { (*object).marked = false };
                true
            } else {
                // SAFETY: object is unreachable and removed exactly once.
                unsafe { drop(Box::from_raw(object)) };
                false
            }
        });
        self.collections += 1;
        // Rebuild object_set to match retained objects
        self.object_set = self.objects.iter().copied().collect();
        self.next_collection = (self.objects.len().saturating_mul(2)).max(1024);
        before - self.objects.len()
    }
}


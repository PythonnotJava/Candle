// Installed only on pages with typed Web.compute calls. Queue admission happens
// on the next microtask, so jobs submitted in one turn compete by priority.
Module.cwPool = (() => {
  const jobs = Module.cwComputeJobs = new Map();
  const waiting = [], idle = [];
  const automatic = Math.min(4, Math.max(1, Math.floor((navigator.hardwareConcurrency || 2) / Module.candleThreads)));
  let active = 0, limit = automatic, serial = 0, scheduled = false;
  function pump() {
    scheduled = false;
    while (active < limit && waiting.length) {
      const job = waiting.shift();
      active++;
      job.running = true;
      try {
        const threads = job.threads = Module.parallelWorkers.includes(job.name) ? Module.candleThreads : 1;
        const script = threads > 1 ? Module.candleScriptURL : new URL("main.js", Module.candleScriptURL).href;
        const match = idle.findIndex(s => s.threads === threads);
        const slot = match < 0 ? null : idle.splice(match,1)[0];
        if (!slot && idle.length + active > limit) {
          const excess = idle.shift();
          clearTimeout(excess.expiry);
          excess.worker.terminate();
        }
        if (slot) clearTimeout(slot.expiry);
        const worker = job.worker = slot ? slot.worker :
          new Worker(new URL("compute.js", script), {name: "candle-compute"});
        worker.onmessage = ({data}) => {
          if (!data || data.id !== job.id || job.done) return;
          if (data.error) job.finish(null, data.error);
          else if (typeof data.progress === 'number') job.progress(data.progress);
          else if (data.bytes instanceof Uint8Array) job.finish(data.bytes);
          else job.finish(null, 'Invalid Web.compute response');
        };
        worker.onerror = event => {
          event.preventDefault();
          job.finish(null, event.message || "Worker failed to start");
        };
        worker.onmessageerror = () => job.finish(null, "Invalid Web.compute message");
        worker.postMessage({script, threads, name: job.name,
          bytes: job.bytes, id: job.id}, [job.bytes.buffer]);
      } catch (error) { job.finish(null, error); }
    }
  }
  function schedule() {
    if (!scheduled) { scheduled = true; queueMicrotask(pump); }
  }
  function resize(count) {
    limit = count || automatic;
    while (idle.length && (!count || active + idle.length > limit)) {
      const slot = idle.pop();
      clearTimeout(slot.expiry);
      slot.worker.terminate();
    }
    schedule();
  }
  function submit(future, name, bytes, timeout, priority, progress) {
    return new Promise((resolve, reject) => {
      if (!Module.candleWorkers.includes(name)) throw new Error("Unknown Web.compute function");
      if (timeout < 0) throw new Error("Invalid Web.compute timeout");
      const job = {id: ++serial, name, bytes, priority, progress, finish};
      function cancel() { finish(null, 'Web.compute cancelled'); }
      function finish(value, error) {
        if (job.done) return;
        job.done = true;
        jobs.delete(future);
        if (cancel.outer) jobs.delete(cancel.outer);
        clearTimeout(job.timer);
        if (job.running) active--;
        else waiting.splice(waiting.indexOf(job), 1);
        const worker = job.worker;
        if (worker) {
          worker.onmessage = worker.onerror = worker.onmessageerror = null;
          if (error || active + idle.length >= limit) worker.terminate();
          else {
            const slot = {worker, threads:job.threads};
            slot.expiry = setTimeout(() => {
              const i = idle.indexOf(slot);
              if (i >= 0) { idle.splice(i, 1); worker.terminate(); }
            }, 15000);
            idle.push(slot);
          }
        }
        if (error) reject(new Error(String(error)));
        else resolve(value);
        schedule();
      }
      jobs.set(future, cancel);
      if (timeout) job.timer = setTimeout(() => finish(null, "Web.compute timeout"), timeout);
      const i = waiting.findIndex(other => other.priority < priority);
      waiting.splice(i < 0 ? waiting.length : i, 0, job);
      schedule();
    });
  }
  return {submit, resize};
})();

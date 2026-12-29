(() => {
  const log = window.actions = [];
  const set = (key, value) => Object.defineProperty(navigator,key,{value,configurable:true});
  let clipboard = "", serial, usb, bt;
  function record(name, data) {
    if (data.length !== 2 || data[0] !== 42 || data[1] !== 43) throw Error("bad byte range");
    log.push(name);
    return data;
  }
  set("clipboard",{writeText:async s=>{clipboard=s;},readText:async()=>clipboard});
  window.showOpenFilePicker = async () => [{name:"test.bin",getFile:async()=>new File([new Uint8Array([99,42,43,88])],"test.bin")}];
  window.showSaveFilePicker = async ({suggestedName}) => ({
    name:suggestedName,createWritable:async()=>({
      write:async b=>record(suggestedName,b),close:async()=>log.push("commit")
    })
  });
  set("serial",{requestPort:async()=>({
    open:async({baudRate})=>log.push(baudRate),
    writable:{getWriter:()=>({write:async b=>{serial=record("serial",b);},releaseLock:()=>{}})},
    readable:{getReader:()=>({read:async()=>({done:false,value:serial}),releaseLock:()=>{}})},
    close:async()=>log.push("serial-close")
  })});
  set("usb",{requestDevice:async({filters})=>({
    open:async()=>log.push(filters[0].vendorId),
    selectConfiguration:async n=>log.push("config"+n),
    claimInterface:async n=>log.push("interface"+n),
    transferOut:async(ep,data)=>{usb=record("usb"+ep,data);return {status:"ok",bytesWritten:data.length};},
    transferIn:async(ep,n)=>({status:"ok",data:new DataView(usb.buffer,ep-1,n)}),
    close:async()=>log.push("usb-close")
  })});
  set("bluetooth",{requestDevice:async()=>({gatt:{connect:async()=>({
    getPrimaryService:async service=>({getCharacteristic:async characteristic=>({
      writeValueWithResponse:async data=>{bt=record(service+"/"+characteristic,data);},
      readValue:async()=>new DataView(bt.buffer)
    })}),
    disconnect:()=>log.push("disconnect")
  })}})});
  set("mediaDevices",{getUserMedia:async opts=>{
    if (!opts.video) throw new DOMException("mock denial","NotAllowedError");
    const stream = new MediaStream();
    stream.getTracks = () => [{label:"camera",stop:()=>log.push("stopped")}];
    return stream;
  }});
})();
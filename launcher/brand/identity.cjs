// Cuba Libre. Regenerate the identity with Node, Playwright and local fonts.
const fs=require('node:fs'),path=require('node:path'),zlib=require('node:zlib');
const {chromium}=require(process.env.CUBA_PLAYWRIGHT||'playwright');
const from=(...f)=>path.join(__dirname,...f);
const data=(name,type)=>'data:'+type+';base64,'+fs.readFileSync(from(name)).toString('base64');
const out=(file,raw)=>fs.writeFileSync(from(file),Buffer.from(raw.split(',').pop(),'base64'));
(async()=>{
 const browser=await chromium.launch({executablePath:process.env.CUBA_CHROMIUM||undefined,headless:true});
 try {
 const page=await browser.newPage();
 await page.setContent('<style>@font-face{font-family:Signature;src:url('+data('../src/fonts/yellowtail-latin.woff2','font/woff2')+')}</style>');
 const art=await page.evaluate(async (emblem)=>{
   await document.fonts.load('256px Signature');
   const img=new Image();img.src=emblem;await img.decode();
   function canvas(w,h){let c=document.createElement('canvas');c.width=w;c.height=h;return c.getContext('2d',{willReadFrequently:true})}
   const icons=[16,24,32,48,64,96,128,256].map(n=>{const s=canvas(n,n);s.drawImage(img,0,0,n,n);return [n,s.canvas.toDataURL()]});
   const g=canvas(2048,600);g.scale(2,2);
   function spark(x,y,r){g.save();g.translate(x,y);g.scale(r,r);
    g.beginPath();g.moveTo(0,-1.25);for(let n=0;n<4;n++){g.quadraticCurveTo(.075,-.09,1.25,0);g.rotate(Math.PI/2)}
    g.fillStyle='#fffbda';g.fill();g.restore()}
   g.font='248px Signature';g.lineJoin='round';g.lineCap='round';g.textAlign='center';const name='Cuba\u2009 Libre';
   const m=g.measureText(name),sx=905/(m.actualBoundingBoxLeft+m.actualBoundingBoxRight),sy=194/(m.actualBoundingBoxAscent+m.actualBoundingBoxDescent);
   g.translate(501,123);g.scale(1,.92);g.rotate(-.044);
   const y=(m.actualBoundingBoxAscent-m.actualBoundingBoxDescent)*.5;
   g.save();g.scale(sx,sy);g.translate((m.actualBoundingBoxLeft-m.actualBoundingBoxRight)/2,y);
   const sign=(stroke,width,fill,dy)=>{g.lineWidth=width;g.strokeStyle=stroke;g.strokeText(name,0,dy);g.fillStyle=fill;g.fillText(name,0,dy)};
   sign('#051c2d',22,'#061e2b',18); sign('#021825',21,'#031a26',0);
   sign('#fa5441',12,'#fc5841',15);sign('#ffb961',11,'#ffb961',9);
   sign('#fff6c3',8,'#fffada',0);
   const top=g.createLinearGradient(0,-m.actualBoundingBoxAscent,0,m.actualBoundingBoxDescent);
   top.addColorStop(0,'#ffffff');top.addColorStop(.58,'#fffbea');top.addColorStop(1,'#ffe491');
   sign('#fffbdf',4,top,-1); g.restore();
   const trail=new Path2D('M-399 141Q-102 75 393 125Q-87 105 -375 158Q-424 163 -399 141Z');
   g.lineWidth=8;g.strokeStyle='#091e2e';g.stroke(trail);
   const sea=g.createLinearGradient(-395,0,385,0);sea.addColorStop(0,'#19b9aa');sea.addColorStop(.64,'#94ffe5');sea.addColorStop(1,'#fff3b1');g.fillStyle=sea;g.fill(trail);
   spark(420,-78,22);spark(463,-50,8);spark(-365,-119,11);
   const o=canvas(320,156);o.imageSmoothingQuality='high';o.drawImage(g.canvas,0,31,320,94);
   const px=o.getImageData(0,0,320,156).data;let bytes='';
   for (let i=0;i<px.length;i+=4){for(let q=0;q<3;q++)bytes+=String.fromCharCode(Math.round(px[i+q]*px[i+3]/255));bytes+=String.fromCharCode(px[i+3])}
   const master=canvas(1024,300);master.imageSmoothingQuality='high';master.drawImage(g.canvas,0,0,1024,300);
   return {icons,main:master.canvas.toDataURL(),overlay:btoa(bytes)};
 },data('isla.svg','image/svg+xml'));
 out('../src/assets/cuba-libre.png',art.main);
 const rec=Buffer.alloc(6+art.icons.length*16);rec.writeUInt16LE(1,2);rec.writeUInt16LE(art.icons.length,4);let off=rec.length;
 const bits=art.icons.map(([n,s],i)=>{const bytes=Buffer.from(s.split(',')[1],'base64'),start=6+16*i;rec[start]=rec[start+1]=n%256;rec.writeUInt16LE(1,start+4);rec.writeUInt16LE(32,start+6);rec.writeUInt32LE(bytes.length,start+8);rec.writeUInt32LE(off,start+12);off+=bytes.length;return bytes});
 fs.writeFileSync(from('../src-tauri/icons/icon.ico'),Buffer.concat([rec,...bits]));
 out('../src/assets/isla.png',art.icons.at(-1)[1]);
 fs.writeFileSync(from('../../crates/larp-gpu/src/overlay/cuba_libre_logo.rgba.zlib'),zlib.deflateSync(Buffer.from(art.overlay,'base64'),{level:9}));
 console.log('Cuba Libre',bits.length,'icon sizes and',Buffer.from(art.overlay,'base64').length,'overlay bytes')
 } finally {await browser.close()}
})().catch(err=>{console.error(err);process.exitCode=1})

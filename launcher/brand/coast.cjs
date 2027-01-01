// An original panoramic dusk on the Malecón. This generator runs only at design time.
const {chromium}=require(process.env.CUBA_PLAYWRIGHT||'playwright');
const fs=require('node:fs'),path=require('node:path');
(async()=>{
 const browser=await chromium.launch({executablePath:process.env.CUBA_CHROMIUM||undefined,headless:true});
 try {
 const page=await browser.newPage();
 const image=await page.evaluate(()=>{
 const c=document.createElement('canvas');c.width=2800;c.height=1400;
 const g=c.getContext('2d',{willReadFrequently:true});g.scale(1.4,1.4);let seed=1928;
 const rand=()=>((seed=Math.imul(seed,1664525)+1013904223>>>0)/4294967296),r=(a,b)=>a+(b-a)*rand();
 const box=(x,y,w,h,k)=>{g.fillStyle=k;g.fillRect(x,y,w,h)};
 const path=(p,col)=>{g.fillStyle=col;g.fill(new Path2D(p))};
 const stroke=(p,col,n)=>{g.strokeStyle=col;g.lineWidth=n;g.stroke(new Path2D(p))};
 function dot(x,y,s,k){g.fillStyle=k;g.beginPath();g.arc(x,y,s,0,Math.PI*2);g.fill()}
 function grad(y,b,a){const t=g.createLinearGradient(0,y,0,b);for(const [n,k] of a)t.addColorStop(n,k);return t}
 function glow(x,y,w,h,color){g.save();g.translate(x,y);g.scale(w,h);let t=g.createRadialGradient(0,0,0,0,0,1);t.addColorStop(0,color);t.addColorStop(1,color.slice(0,7)+'00');box(-1,-1,2,2,t);g.restore()}
 box(0,0,2000,530,grad(0,530,[[0,'#082138'],[.25,'#12485a'],[.45,'#32717b'],[.69,'#e0776b'],[.84,'#ff955b'],[1,'#ffdb85']]));
 glow(1360,492,830,460,'#ff684dc9');glow(1350,479,351,281,'#ffb457f0');
 for(let i=0;i<190;i++){const x=r(0,2000),y=r(0,285);dot(x,y,r(.45,1.65),'rgba(255,244,204,'+(1-y/300)*r(.15,.83)+')')}
 function star(x,y,s){g.save();g.translate(x,y);g.scale(s,s);path('M0 -1Q.06 -.05 .78 0Q.06 .05 0 1Q-.06 .05 -.78 0Q-.06 -.05 0 -1','#fff9da');g.restore()}
 star(1131,152,8);star(1704,104,11);star(837,195,5);star(718,58,8);
 function cloud(x,y,length,h,alpha){g.save();g.translate(x,y);g.scale(length/480,h/76);g.globalAlpha=alpha;
 path('M-34 74Q46 66 66 59Q106 55 145 54Q165 43 219 41Q240 11 275 21Q303 -4 327 9Q367 12 372 38Q405 29 416 46Q438 56 494 61Q260 61 203 71Z','#ffc789');
 path('M0 72Q76 63 86 60L166 56Q185 45 235 44Q244 30 277 26Q340 -10 371 42Q413 34 420 51L485 60Q296 57 133 68Z','#ec866c');
 path('M213 55Q258 46 334 47L398 53Z','#af6670');g.restore()}
 cloud(775,245,459,57,.7);cloud(1510,172,740,112,.54);cloud(680,335,515,65,.56);cloud(1380,318,480,60,.75);
 const sunX=1355;dot(sunX,398,117,'#ffef9f');g.save();g.beginPath();g.arc(sunX,398,117,0,Math.PI*2);g.clip();box(1210,274,290,245,grad(275,518,[[0,'#ffffd0'],[.65,'#ffe881'],[1,'#ffbd50']]));g.restore();
 for(let i=0;i<9;i++)box(1000+r(0,334),368+i*16,r(140,650),i<3?1.5:i*.7,'#ff8b5a68');
 for(let i=0;i<65;i++){const x=r(380,2000),y=r(280,480);box(x,y,r(45,305),r(.3,2.0),'#ffd79947')}
 function gull(x,y,s,a){g.save();g.translate(x,y);g.rotate(a);g.scale(s,s);path('M-22 -6Q-10 -10 0 -1Q10 -7 21 -3Q9 -3 0 4Q-9 -5 -22 -6','#193648');g.restore()}
 gull(1188,251,.9,-.08);gull(1240,212,.52,.22);gull(1130,284,.55,-.33);gull(1480,348,.43,-.12);
 const far='#9d5860';
 for(let i=0;i<3;i++){let p='M0 505';for(let x=0;x<=2100;x+=65)p+=' L'+x+' '+(489+Math.sin(x*.019+i)*11+r(-18,10)+i*9);path(p+'V530H0Z',[far+'55',far+'88',far][i])}
 box(0,516,2000,525,grad(516,956,[[0,'#cb7171'],[.075,'#607887'],[.26,'#16717d'],[.62,'#0e4554'],[1,'#062239']]));
 glow(1345,530,381,225,'#ff9b668c');
 for(let i=0;i<2800;i++){
 const y=r(516,960),d=(y-516)/446,x=r(0,2000),l=r(3,34)+d*r(1,111),h=r(.3,2.4)+d*2;
 box(x,y,l,h,rand()>.51?'#061c3839':(y<570?'#ffc38e44':'#7bfff02c'))}
 for(let i=0;i<320;i++){let a=rand(),y=516+a*a*270,w=15+a*80;const x=sunX+r(-w,w)+r(-w*.8,w*.8);box(x-r(3,18),y,r(8,79),r(.6,3),a<.45?'#ffe784b8':(a<.8?'#ffae5d99':'#ffb7784a'))}
 for(let i=0;i<130;i++){let x=r(0,1140),h=r(6,63),w=r(5,37);box(x,517-h,w,h,'#503c52');box(x+4,514-h,w-9,6,'#503c52')}
 // The old fort, its watch tower and lantern
 path('M850 522L895 496L954 484L1010 485L1063 479L1100 489L1150 492L1182 508L1230 517L1234 524Z','#24364b');
 path('M954 483L1028 454L1132 462L1137 499L1087 495L1082 486L947 498Z','#543949');
 box(974,458,132,7,'#213246');box(1075,465,43,29,'#c46752');
 path('M1025 462L1034 388L1053 388L1062 462Z','#472f3b');
 path('M1044 456L1046 393L1053 389L1062 458Z','#ffb062');
 box(1027,381,33,8,'#243047');box(1033,363,21,19,'#153146');box(1036,368,15,12,'#fff09a');
 path('M1027 366L1043 354L1060 366Z','#122f42');box(1042,344,2,15,'#142d40');glow(1046,375,49,37,'#ffdc7f8a');
 for(let n=0;n<6;n++)box(1080+n*6,471,2,8,'#48273b');
 // Seafront facades, rooflines, balconies and the dome
 for(let lay=0;lay<3;lay++){
 let x=1437+lay*53;
 while(x<2100){let w=r(16,54),h=r(25,92)+Math.min(135,(x-1440)*.24)-lay*12,y=518-h+lay*9;
 const front=['#84445a','#493552','#192e43'][lay],edge=['#b85c52','#ac5152','#9d4848'][lay];
 box(x,y,w,h,front);box(x,y,w*.18,h,edge);box(x-2,y-2,w+5,4,front);box(x+w*.42,y-7,w*.3,8,front);
 for(let j=7;j<h-4;j+=10)for(let k=4;k<w-2;k+=8)box(x+k,y+j,3,5,rand()>.68?'#ffcb71':'#152b433d');
 x+=w+r(0,8)}
 }
 const dome='#25314a';
 box(1573,355,56,124,dome);box(1564,373,73,9,dome);box(1570,342,62,12,dome);
 path('M1573 346Q1571 314 1597 298L1600 282L1605 299Q1630 315 1627 346Z',dome);
 path('M1573 344Q1571 314 1597 298Q1580 316 1580 345Z','#ffb358');
 for(let x=1577;x<1627;x+=8)box(x,357,3,13,'#ffc672');
 box(1597,282,7,18,dome);box(1600,267,2,20,dome);
 // Coconut palm silhouette, with individual cut leaflets
 function palm(x,y,s,angle,col){
 g.save();g.translate(x,y);g.rotate(angle);g.scale(s,s);
 path('M-17 0Q24 -176 4 -318L-2 -318Q2 -162 -45 0Z',col);
 g.translate(0,-318);
 for(let side of [-1,1]){g.save();g.scale(side,1);
 for(let [vx,vy,bend] of [[85,-103,-38],[159,-58,-64],[193,15,-52],[163,87,-42],[67,114,-28],[120,-18,-38]]){
 const yy=vy*r(.82,1.22),len=vx*r(.77,1.15), curve=t=>t*yy+4*bend*t*(1-t);
 stroke('M0 0 Q'+len*.5+' '+(yy*.5+2*bend)+' '+len+' '+yy,col,3);
 for(let i=0;i<29;i++){let t=i/29,xx=t*len,y=curve(t),dx=r(.10,.24)*len*(1-t*.58),dy=(r(15,24)+Math.sin(Math.PI*t)*r(12,40))*(1-t*.55);
 g.fillStyle=col;g.beginPath();g.moveTo(xx,y-1);g.quadraticCurveTo(xx+dx,y+dy*.45,xx+dx+2,y+dy);g.quadraticCurveTo(xx+dx*.5,y+dy*.3,xx+len*.055,curve(t+.055));g.fill()}
 }
 g.restore()}g.restore()}
 for(let j=0;j<18;j++)palm(1490+j*34,534,r(.11,.29),r(-.2,.2),'#152a3a');
 path('M1448 540Q1693 527 2010 511V1000H1395Q2250 590 1481 557L1448 555Z','#102b3c');
 path('M1481 557Q2250 590 1717 1010H1405Q2250 590 1481 557Z','#1b4550');
 stroke('M1481 557Q2250 590 1610 1008','#f38c58',2);
 stroke('M1481 557Q2250 590 1405 1010','#0b1c29',23);
 stroke('M1481 557Q2250 590 1405 1010','#ffbe6e',3);
 for(let [x,y,s] of [[1660,576,.33],[1782,604,.6],[1933,716,1.08],[2048,930,1.42]]){
 box(x,y-142*s,4*s,143*s,'#071c29');box(x-4*s,y-149*s,12*s,14*s,'#ffc769');dot(x+2*s,y-150*s,7*s,'#0c2434');glow(x,y-140*s,42*s,43*s,'#ffa648ad')}
 palm(1822,600,.88,-.25,'#102233');palm(1950,645,1.36,-.15,'#091f2f');palm(2070,655,1.69,-.22,'#061a28');
 palm(140,605,1.56,.16,'#0a1e2c');palm(270,600,.79,.18,'#0a2032');
 // Lateen rig and a small wake
 path('M1202 596L1264 596L1256 603L1213 603Z','#11293a');box(1230,545,2,52,'#172a3d');
 path('M1234 541L1258 591L1234 591Z','#ffe4a0');path('M1227 555L1228 591L1208 591Z','#f9915f');
 box(1185,606,88,2,'#ffc674');
 glow(208,485,925,845,'#06172ee6');
 const t=g.getImageData(0,0,c.width,c.height);for(let n=0;n<t.data.length;n+=4){let d=(rand()+rand()-1)*8;for(let i=0;i<3;i++)t.data[n+i]+=d}g.putImageData(t,0,0);
 return c.toDataURL('image/webp',.94).split(',')[1]});
 fs.writeFileSync(path.join(__dirname,'../src/assets/malecon.webp'),Buffer.from(image,'base64'));
 }finally{await browser.close()}
})().catch(err=>{console.error(err);process.exitCode=1})

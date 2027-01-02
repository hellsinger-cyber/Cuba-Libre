//! Build the six dual-format readers from the exact HF5 shaders. No changes to larp-pack.
//! Based on the storage layout from aa-stdioh, Tequila #154, GPL-3.0-or-later.
use std::{env,fs,path::{Path,PathBuf},process::Command};

const READERS: [(&str,usize); 6] = [
    ("08e50a381bf0a55d",2), ("0fa0a1fcb90a8d21",2), ("381ef16494cc782d",4),
    ("41d9434155880e8a",2), ("6d7fe7745ab9c6d8",4), ("8e5d070d8d4793ea",4),
];

fn rewrite(name: &str, src: &str, expected: usize) -> String {
    let (a,t) = src.split_once("\nuint rt_triangle(uint copy, uint geometry, uint primitive)\n{").expect("triangle helper");
    let (_,b) = t.split_once("\n}\n").expect("triangle helper end");
    let mut dst = format!("{a}\n#include \"kept_normals.hlsli\"\n{b}").replace("rt_triangle(", "kept_triangle(");
    let mut names = std::collections::BTreeSet::new();
    for (_,suffix) in dst.match_indices("rt_pool.Load").map(|(i,_)|(i,&dst[i..])) {
        let v = suffix.split_once('(').unwrap().1.split([' ',')']).next().unwrap();
        assert!(v.starts_with("rq") && v.ends_with("_tri"),"unknown triangle access {name}");
        names.insert(v.to_string());
    }
    assert_eq!(names.len(),expected,"unexpected RT lookup count for {name}");
    for v in names {
        for c in 0..3 {
            let at = 12*c;
            let xyz = format!("kept_corner({v}, {c}u)");
            if c==0 {dst=dst.replace(&format!("asfloat(rt_pool.Load3({v}))"),&xyz);}
            dst=dst.replace(&format!("asfloat(rt_pool.Load3({v} + {at}u))"),&xyz);
            for (off,axis) in [(0,'x'),(4,'y'),(8,'z')] {
                let w=format!("asuint({xyz}.{axis})");
                dst=dst.replace(&format!("rt_pool.Load({v} + {}u)",at+off),&w)
                       .replace(&format!("rt_pool.Load({v} + {at}u + {off}u)"),&w);
            }
            assert!(dst.contains(&xyz),"{name} missing {xyz}");
        }
    }
    assert!(!dst.contains("rt_pool."),"{name} contains unrecognized triangle reads");
    dst
}

pub fn write(){
    let out=PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let roots=[Path::new("../../../shaders/native-replace"),Path::new("../../../shaders/replace")];
    let dxc=env::var_os("DXC").unwrap_or_else(||"dxc".into());
    println!("cargo:rerun-if-env-changed=DXC");
    for dir in roots {
        println!("cargo:rerun-if-changed={}",dir.display());
    }
    for source in ["shaders/rays.hlsl","shaders/rays_normals.hlsl","shaders/programs/kept_normals.hlsli"] {
        println!("cargo:rerun-if-changed={source}");
    }
    let compile=|src:&Path,entry:&str,name:&str|{
        let run=Command::new(&dxc)
            .args(["-nologo","-T","cs_6_6","-E",entry,"-HV","2021","-O3","-Qstrip_reflect","-D","LARP_SUN_BLOCK=1"])
            .args(["-I","shaders/programs"]).arg("-I").arg(roots[0]).arg("-I").arg(roots[1])
            .arg(src).arg("-Fo").arg(out.join(format!("{name}.dxil"))).output().expect("HF6 needs Windows SDK DXC");
        assert!(run.status.success(),"HF6 {name}: {}",String::from_utf8_lossy(&run.stderr));
    };
    compile(Path::new("shaders/rays_normals.hlsl"),"normals","hf6_writer");
    for (name,n) in READERS {
        let path=roots.iter().map(|d|d.join(format!("{name}.compute.hlsl"))).find(|p|p.is_file()).unwrap();
        let source=fs::read_to_string(path).unwrap();
        let clean:String=source.lines().filter(|l| !l.trim_start().starts_with("rt_counts.") && !l.contains("rt_counts : register(u252")).map(|l|l.to_owned()+"\n").collect();
        let original=out.join(format!("{name}_original.hlsl"));
        fs::write(&original,&clean).unwrap();
        compile(&original,"main",&format!("{name}_original"));
        let changed=out.join(format!("{name}_hf6.hlsl"));
        fs::write(&changed,rewrite(name,&clean,n)).unwrap();
        compile(&changed,"main",&format!("{name}_hf6"));
    }
}

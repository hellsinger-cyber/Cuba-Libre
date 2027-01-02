// Full material shaders and synthetic input only. No game inputs or assets.
#define NOMINMAX
#include <windows.h>
#include <dxgi1_6.h>
#include <d3d12.h>
#include <wrl/client.h>
#include <algorithm>
#include <vector>
#include <array>
#include <fstream>
#include <stdexcept>
#include <cstdio>
#include <cmath>

using Microsoft::WRL::ComPtr;
using std::vector;
#define CHECK(expr) do { HRESULT hr_ = (expr); if (FAILED(hr_)) { std::printf("HRESULT %08lx at line %d\n",hr_,__LINE__); throw std::runtime_error(#expr); } } while(0)
constexpr UINT W = 1968, H = 1104, N = W*H, frames=8, warm=6, pairs=32;
constexpr UINT count=N*frames, bytes=sizeof(float)*count, nqueries=(warm+pairs)*4;

auto load(const char* name) {
    std::ifstream stream(name, std::ios::binary|std::ios::ate);
    if(!stream) throw std::runtime_error(name);
    vector<char> b(static_cast<size_t>(stream.tellg()));
    stream.seekg(0);
    if(!stream.read(b.data(), b.size())) throw std::runtime_error(name);
    return b;
}

double q(vector<double> times, double frac) {
    std::sort(times.begin(),times.end());
    return times[size_t(frac*(times.size()-1)+0.5)];
}


constexpr UINT pitch=(4*W+255)&~255u, stride=pitch*H, planes=frames+3;
void coverage(const UINT* d,UINT mask){
    UINT hist[2][9]={}, missed=0,bad=0,diffs[4]={},changedAux[3]={},first=0;
    for(UINT y=0;y<H;++y)for(UINT x=0;x<W;++x){
        UINT section=mask?x/(W/4):0;
        auto get=[&](UINT t,UINT plane){return d[((t*planes+plane)*stride+y*pitch)/4+x];};
        UINT cnt[2]={};
        for(UINT n=0;n<frames;++n){
            UINT a=get(0,n),b=get(1,n);
            if(a!=b)++diffs[section];
            if((a!=1 && a!=4) || (b!=1 && b!=4)){
                if(section!=1 && section!=3)++bad;
            }
            if(a!=b && !n)++first;
            cnt[0]+=!!(a&4);cnt[1]+=!!(b&4);
        }
        if(!section){++hist[0][cnt[0]];++hist[1][cnt[1]];missed+=cnt[1]!=1;}
        for(UINT n=0;n<3;++n)changedAux[n]+=get(0,n+frames)!=get(1,n+frames);
    }
    printf("GI changes per region [dry 29 / wet 29 / underwater 29 / dry 0] %u %u %u %u; frame 0 changed %u; invalid dry flags %u\n",diffs[0],diffs[1],diffs[2],diffs[3],first,bad);
    printf("Class/specular-NR/diffuse-NR changed pixels at phase 7: %u %u %u\n",changedAux[0],changedAux[1],changedAux[2]);
    for(UINT t=0;t<2;++t){
        printf("%s hits per dry pixel histogram: ",t?"NEW":"OLD");
        for(auto c:hist[t])printf("%u ",c);
        printf("unsampled=%f%%\n",100.*hist[t][0]/(mask?N/4:N));
    }
    if(missed||bad||first||!diffs[0]||diffs[1]||diffs[2]||diffs[3]||changedAux[0]||changedAux[1]||changedAux[2])throw std::runtime_error("Coverage or invariants failed");
}
int main(int argc, char **argv) try {
    ComPtr<IDXGIFactory6> factory;
    CHECK(CreateDXGIFactory1(IID_PPV_ARGS(&factory)));
    ComPtr<IDXGIAdapter1> adapter;
    CHECK(factory->EnumAdapterByGpuPreference(0,DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,IID_PPV_ARGS(&adapter)));
    DXGI_ADAPTER_DESC1 ad{}; CHECK(adapter->GetDesc1(&ad));
    printf("adapter=%ls\n",ad.Description);
    if(ad.VendorId!=0x10de) throw std::runtime_error("NVIDIA adapter unavailable");
    ComPtr<ID3D12Device> device;
    CHECK(D3D12CreateDevice(adapter.Get(),D3D_FEATURE_LEVEL_12_0,IID_PPV_ARGS(&device)));
    ComPtr<ID3D12CommandQueue> queue;
    D3D12_COMMAND_QUEUE_DESC qd{};
    CHECK(device->CreateCommandQueue(&qd,IID_PPV_ARGS(&queue)));
    UINT64 freq=0; CHECK(queue->GetTimestampFrequency(&freq));
    printf("%ux%u full material shaders, p=0.125, timestamp frequency %llu, %u warmup and %u timed pairs, %u dispatches per batch.\n",W,H,freq,warm,pairs,frames);
    ComPtr<ID3D12Fence> fence;
    CHECK(device->CreateFence(0,D3D12_FENCE_FLAG_NONE,IID_PPV_ARGS(&fence)));
    UINT64 done=0;
    auto buffer=[&](UINT64 len, bool gpu){
        D3D12_HEAP_PROPERTIES heap{};
        heap.Type=gpu?D3D12_HEAP_TYPE_DEFAULT:D3D12_HEAP_TYPE_READBACK;
        heap.CreationNodeMask=heap.VisibleNodeMask=1;
        D3D12_RESOURCE_DESC d{};
        d.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;
        d.Width=len; d.Height=1; d.DepthOrArraySize=d.MipLevels=1; d.SampleDesc.Count=1;
        d.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
        if(gpu) d.Flags=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        ComPtr<ID3D12Resource> r;
        CHECK(device->CreateCommittedResource(&heap,D3D12_HEAP_FLAG_NONE,&d,gpu?D3D12_RESOURCE_STATE_UNORDERED_ACCESS:D3D12_RESOURCE_STATE_COPY_DEST,nullptr,IID_PPV_ARGS(&r)));
        return r;
    };

    auto readback=buffer(2ull*planes*stride,false),times=buffer(nqueries*8ull,false);
    D3D12_QUERY_HEAP_DESC query{}; query.Type=D3D12_QUERY_HEAP_TYPE_TIMESTAMP; query.Count=nqueries;
    ComPtr<ID3D12QueryHeap> heap;
    CHECK(device->CreateQueryHeap(&query,IID_PPV_ARGS(&heap)));

    D3D12_ROOT_PARAMETER rp[10]{};
    for(UINT i=0;i<6;++i){
        rp[i].ParameterType=D3D12_ROOT_PARAMETER_TYPE_CBV;
        rp[i].Descriptor={i?127+i:0,i?1u:0u};
    }
    for(UINT i=0;i<3;++i){
        rp[6+i].ParameterType=D3D12_ROOT_PARAMETER_TYPE_SRV;
        rp[6+i].Descriptor={128+i,1};
    }
    D3D12_DESCRIPTOR_RANGE ranges[]={{D3D12_DESCRIPTOR_RANGE_TYPE_SRV,20,0,2,0},{D3D12_DESCRIPTOR_RANGE_TYPE_UAV,7,0,2,20}};
    rp[9].ParameterType=D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE;
    rp[9].DescriptorTable={2,ranges};
    D3D12_STATIC_SAMPLER_DESC ss{};
    ss.Filter=D3D12_FILTER_MIN_MAG_MIP_POINT;
    ss.AddressU=ss.AddressV=ss.AddressW=D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
    ss.ComparisonFunc=D3D12_COMPARISON_FUNC_ALWAYS;ss.MaxLOD=100.f;ss.MaxAnisotropy=1;
    D3D12_ROOT_SIGNATURE_DESC rd{};rd.NumParameters=10;rd.pParameters=rp;
    rd.NumStaticSamplers=1;rd.pStaticSamplers=&ss;
    ComPtr<ID3DBlob> blob,error;
    CHECK(D3D12SerializeRootSignature(&rd,D3D_ROOT_SIGNATURE_VERSION_1,&blob,&error));
    ComPtr<ID3D12RootSignature> root;
    CHECK(device->CreateRootSignature(0,blob->GetBufferPointer(),blob->GetBufferSize(),IID_PPV_ARGS(&root)));
    ComPtr<ID3D12PipelineState> states[2];
    for(UINT t=0;t<2;++t){
        auto code=load(t?"proposed.dxil":"original.dxil");
        D3D12_COMPUTE_PIPELINE_STATE_DESC pso{};pso.pRootSignature=root.Get();pso.CS={code.data(),code.size()};
        CHECK(device->CreateComputePipelineState(&pso,IID_PPV_ARGS(&states[t])));
    }
    std::ofstream csv(argc>1 ? argv[1] : "times.csv");csv<<"paint_percent,pair,first,old_us,new_us\n";
    for(UINT mask:{3u,0u}){
        ComPtr<ID3D12CommandAllocator> ca;
        ComPtr<ID3D12GraphicsCommandList> cl;
        CHECK(device->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT,IID_PPV_ARGS(&ca)));
        CHECK(device->CreateCommandList(0,D3D12_COMMAND_LIST_TYPE_DIRECT,ca.Get(),nullptr,IID_PPV_ARGS(&cl)));

        D3D12_DESCRIPTOR_HEAP_DESC hd{};
        hd.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        hd.Flags=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;hd.NumDescriptors=27;
        ComPtr<ID3D12DescriptorHeap> dh;
        CHECK(device->CreateDescriptorHeap(&hd,IID_PPV_ARGS(&dh)));
        auto desc=[&](UINT i){
            D3D12_CPU_DESCRIPTOR_HANDLE h=dh->GetCPUDescriptorHandleForHeapStart();
            h.ptr+=i*device->GetDescriptorHandleIncrementSize(hd.Type);return h;
        };
        auto transition=[&](ID3D12Resource* tex,D3D12_RESOURCE_STATES before,D3D12_RESOURCE_STATES after){
            D3D12_RESOURCE_BARRIER b{};b.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
            b.Transition={tex,D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,before,after};cl->ResourceBarrier(1,&b);
        };
        auto upload=[&](UINT len){
            D3D12_HEAP_PROPERTIES h{};h.Type=D3D12_HEAP_TYPE_UPLOAD;h.CreationNodeMask=h.VisibleNodeMask=1;
            auto d=times->GetDesc(); d.Width=len;
            ComPtr<ID3D12Resource> r;
            CHECK(device->CreateCommittedResource(&h,D3D12_HEAP_FLAG_NONE,&d,D3D12_RESOURCE_STATE_GENERIC_READ,nullptr,IID_PPV_ARGS(&r)));
            return r;
        };
        auto texture=[&](DXGI_FORMAT fmt,bool uav){
            D3D12_HEAP_PROPERTIES h{};h.Type=D3D12_HEAP_TYPE_DEFAULT;h.CreationNodeMask=h.VisibleNodeMask=1;
            D3D12_RESOURCE_DESC d{};d.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;d.Width=W;d.Height=H;
            d.DepthOrArraySize=d.MipLevels=1;d.Format=fmt;d.SampleDesc.Count=1;
            if(uav)d.Flags=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
            ComPtr<ID3D12Resource> r;
            CHECK(device->CreateCommittedResource(&h,D3D12_HEAP_FLAG_NONE,&d,uav?D3D12_RESOURCE_STATE_UNORDERED_ACCESS:D3D12_RESOURCE_STATE_COPY_DEST,nullptr,IID_PPV_ARGS(&r)));
            return r;
        };
        constexpr UINT bsize=1<<20;
        auto up=upload(bsize+10*stride);
        UINT* ptr0=nullptr;CHECK(up->Map(0,nullptr,reinterpret_cast<void**>(&ptr0)));memset(ptr0,0,bsize);
        auto flt=[](float v){UINT u;memcpy(&u,&v,sizeof(u));return u;};
        constexpr UINT c0=4096,cam=4096*10,env=cam+4096,bit=65536;
        for(UINT i=0;i<8;i++){
            UINT* c=ptr0+c0/4+256*i;
            c[4*31+3]=1;c[4*24]=i;c[4*16+1]=c[4*16+3]=flt(0.125f);
        }
        ptr0[cam/4+68/4]=flt(float(W));ptr0[cam/4+72/4]=flt(float(H));
        ptr0[cam/4+76/4]=flt(1.f/W);ptr0[cam/4+80/4]=flt(1.f/H);
        ptr0[cam/4+48/4]=flt(-1.f); // constant view vector
        ptr0[env/4+900/4]=W;ptr0[env/4+904/4]=H;
        ComPtr<ID3D12Resource> srv[20],uav[7];
        auto loc=[&](ID3D12Resource* res,UINT offset,DXGI_FORMAT fmt){
            D3D12_TEXTURE_COPY_LOCATION loc0{};loc0.pResource=res;loc0.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
            loc0.PlacedFootprint={offset,{fmt,W,H,1,pitch}};return loc0;
        };
        UINT offset=bsize;
        for(UINT i=0;i<20;i++){
            D3D12_SHADER_RESOURCE_VIEW_DESC d{};
            d.Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
            if(i<4||i==17){
                d.ViewDimension=D3D12_SRV_DIMENSION_BUFFER;
                d.Format=i==17?DXGI_FORMAT_R32_FLOAT:DXGI_FORMAT_R32_TYPELESS;
                d.Buffer.FirstElement=bit/4;d.Buffer.NumElements=(bsize-bit)/4;
                if(i!=17)d.Buffer.Flags=D3D12_BUFFER_SRV_FLAG_RAW;
                device->CreateShaderResourceView(up.Get(),&d,desc(i));continue;
            }
            d.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2D;
            d.Format=i==4||i==8?DXGI_FORMAT_R32_FLOAT:DXGI_FORMAT_R8G8B8A8_UNORM;
            d.Texture2D.MipLevels=1;
            if(i==4||i==6||i==7||i==8||i==10||i==11||i==12||i==13||i==14){
                srv[i]=texture(d.Format,false);
                for(UINT y=0;y<H;y++)for(UINT x=0;x<W;x++){
                    UINT section=mask?x/(W/4):0u;
                    UINT val=0;
                    switch(i){
                      case 4:val=flt(.5f);break;
                      case 6:val=(section==3?0u:29u)<<24;break;
                      case 7:val=section==1?0x00808080u:0xff808080u;break;
                      case 8:val=section==2?0x3f80ffffu:0;break;
                      case 10:val=0x808080a0u;break;
                      case 11:val=0x40808080u;break;
                    }
                    ptr0[(offset+y*pitch)/4+x]=val;
                }
                auto src=loc(up.Get(),offset,d.Format);
                D3D12_TEXTURE_COPY_LOCATION dst{};dst.pResource=srv[i].Get();
                cl->CopyTextureRegion(&dst,0,0,0,&src,nullptr);
                transition(srv[i].Get(),D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
                offset+=stride;
            }
            device->CreateShaderResourceView(srv[i].Get(),&d,desc(i));
        }
        up->Unmap(0,nullptr);
        for(UINT i=0;i<7;i++){
            D3D12_UNORDERED_ACCESS_VIEW_DESC d{};d.ViewDimension=D3D12_UAV_DIMENSION_TEXTURE2D;
            d.Format=i==2||i==4?DXGI_FORMAT_R8G8B8A8_UNORM:DXGI_FORMAT_R32_FLOAT;
            if(i==1||i==2||i==4||i==5)uav[i]=texture(d.Format,true);
            device->CreateUnorderedAccessView(uav[i].Get(),nullptr,&d,desc(i+20));
        }
        cl->SetComputeRootSignature(root.Get());
        ID3D12DescriptorHeap* heaps[]={dh.Get()};cl->SetDescriptorHeaps(1,heaps);
        auto base=up->GetGPUVirtualAddress();
        for(UINT i=0;i<6;i++)cl->SetComputeRootConstantBufferView(i,base);
        cl->SetComputeRootShaderResourceView(6,base+cam);
        cl->SetComputeRootShaderResourceView(7,base);
        cl->SetComputeRootShaderResourceView(8,base+env);
        cl->SetComputeRootDescriptorTable(9,dh->GetGPUDescriptorHandleForHeapStart());
        auto copyout=[&](UINT t,UINT plane,UINT i){
            auto tex=uav[i].Get();
            transition(tex,D3D12_RESOURCE_STATE_UNORDERED_ACCESS,D3D12_RESOURCE_STATE_COPY_SOURCE);
            auto dst=loc(readback.Get(),(t*planes+plane)*stride,tex->GetDesc().Format);
            D3D12_TEXTURE_COPY_LOCATION src{};src.pResource=tex;
            cl->CopyTextureRegion(&dst,0,0,0,&src,nullptr);
            transition(tex,D3D12_RESOURCE_STATE_COPY_SOURCE,D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        };
        auto batch=[&](UINT t,bool check=false){
            cl->SetPipelineState(states[t].Get());
            for(UINT f=0;f<frames;++f){
                cl->SetComputeRootConstantBufferView(3,base+c0+1024*f);
                cl->Dispatch(W/8,H/8,1);
                D3D12_RESOURCE_BARRIER b{}; b.Type=D3D12_RESOURCE_BARRIER_TYPE_UAV;
                cl->ResourceBarrier(1,&b);
                if(check)copyout(t,f,5);
            }
            if(check){copyout(t,frames,1);copyout(t,frames+1,2);copyout(t,frames+2,4);}
        };
        for(UINT i=0;i<warm+pairs;++i){
            for(UINT j=0;j<2;++j){
                UINT t=(i&1)^j;
                cl->EndQuery(heap.Get(),D3D12_QUERY_TYPE_TIMESTAMP,i*4+t*2);
                batch(t);
                cl->EndQuery(heap.Get(),D3D12_QUERY_TYPE_TIMESTAMP,i*4+t*2+1);
            }
        }
        cl->ResolveQueryData(heap.Get(),D3D12_QUERY_TYPE_TIMESTAMP,0,nqueries,times.Get(),0);
        for(UINT t=0;t<2;++t){
            batch(t,true);
        }
        CHECK(cl->Close());
        ID3D12CommandList* cmds[]={cl.Get()};
        queue->ExecuteCommandLists(1,cmds);
        CHECK(queue->Signal(fence.Get(),++done));
        CHECK(fence->SetEventOnCompletion(done,nullptr));
        CHECK(device->GetDeviceRemovedReason());
        void* ptr=nullptr;
        CHECK(times->Map(0,nullptr,&ptr));
        auto stamp=static_cast<UINT64*>(ptr);
        vector<double> old,newer,delta;
        for(UINT i=warm;i<warm+pairs;++i){
            double scale=1000000.0/freq/frames;
            double a=double(stamp[i*4+1]-stamp[i*4])*scale,b=double(stamp[i*4+3]-stamp[i*4+2])*scale;
            old.push_back(a);newer.push_back(b);delta.push_back(b-a);
            csv<<(mask?25:100)<<","<<i-warm<<","<<((i&1)?"new":"old")<<","<<a<<","<<b<<"\n";
        }
        times->Unmap(0,nullptr);
        printf("paint=%d%% old_median_us=%.5f new_median_us=%.5f paired_delta_us_[p10,p50,p90]=[%.5f,%.5f,%.5f]\n",mask?25:100,q(old,.5),q(newer,.5),q(delta,.1),q(delta,.5),q(delta,.9));
        CHECK(readback->Map(0,nullptr,&ptr));

        coverage(static_cast<UINT*>(ptr),mask);
        readback->Unmap(0,nullptr);
    }
    puts("PASS (full DXIL with synthetic textures, no game or framerate measurement)");
    return 0;
} catch(const std::exception& e){printf("FAIL: %s\n",e.what());return 2;}

; FLUX compiler native output (LLVM IR backend)
source_filename = "flux"
target triple = "arm64-apple-macosx14.0.0"

declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)
declare void @__flux_bounds_fail(i64, i64) noreturn cold nounwind
declare void @__flux_print_newline() nounwind
declare void @__flux_print_i64(i64) nounwind

define i32 @main() {
b0:
  %v2 = alloca [32768 x i8], align 8
  %v10 = alloca [32768 x i8], align 8
  br label %b1
b1:
  %v66 = phi i64 [ 0, %b0 ], [ %v9, %b2 ]
  %v5 = icmp ult i64 %v66, 4096
  br i1 %v5, label %b2, label %b3
b2:
  %t0 = mul i64 %v66, 8
  %v7 = getelementptr i8, ptr %v2, i64 %t0
  store i64 0, ptr %v7
  %v9 = add i64 %v66, 1
  br label %b1
b3:
  call void @llvm.memcpy.p0.p0.i64(ptr %v10, ptr %v2, i64 32768, i1 false)
  br label %b19
b4:
  br label %b5
b5:
  %v68 = phi i64 [ 0, %b4 ], [ %v62, %b7 ]
  %v69 = phi i64 [ 0, %b4 ], [ %v64, %b7 ]
  %v33 = icmp ult i64 %v69, 2000
  br i1 %v33, label %b6, label %b8
b6:
  br label %b9
b7:
  %v64 = add i64 %v69, 1
  br label %b5
b8:
  call void @__flux_print_i64(i64 %v68)
  call void @__flux_print_newline()
  ret i32 0
b9:
  %v71 = phi i64 [ 0, %b6 ], [ %v57, %b11 ]
  %v73 = phi i64 [ 0, %b6 ], [ %v59, %b11 ]
  %v40 = icmp ult i64 %v73, 4096
  br i1 %v40, label %b10, label %b12
b10:
  br i1 %v40, label %b13, label %b14
b11:
  %v59 = add i64 %v73, 1
  br label %b9
b12:
  %v62 = add i64 %v68, %v71
  br label %b7
b13:
  %t1 = mul i64 %v73, 8
  %v43 = getelementptr i8, ptr %v10, i64 %t1
  %v44 = load i64, ptr %v43
  %v45 = mul i64 %v44, 3
  %v47 = add i64 %v45, %v69
  %v48 = and i64 %v47, 1023
  br i1 %v40, label %b15, label %b16
b14:
  call void @__flux_bounds_fail(i64 %v73, i64 4096)
  unreachable
b15:
  store i64 %v48, ptr %v43
  br i1 %v40, label %b17, label %b18
b16:
  call void @__flux_bounds_fail(i64 %v73, i64 4096)
  unreachable
b17:
  %v56 = load i64, ptr %v43
  %v57 = add i64 %v71, %v56
  br label %b11
b18:
  call void @__flux_bounds_fail(i64 %v73, i64 4096)
  unreachable
b19:
  %v74 = phi i64 [ 0, %b3 ], [ %v78, %b21 ]
  %v75 = icmp ult i64 %v74, 4096
  br i1 %v75, label %b20, label %b4
b20:
  %v76 = mul i64 %v74, 17
  %v77 = add i64 %v76, 3
  br label %b22
b21:
  %v78 = add i64 %v74, 1
  br label %b19
b22:
  %v79 = urem i64 %v77, 97
  br label %b23
b23:
  %t2 = mul i64 %v74, 8
  %v80 = getelementptr i8, ptr %v10, i64 %t2
  store i64 %v79, ptr %v80
  br label %b21
}


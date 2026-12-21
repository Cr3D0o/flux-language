; FLUX compiler native output (LLVM IR backend)
source_filename = "flux"
target triple = "arm64-apple-macosx14.0.0"

declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)
declare void @__flux_free(ptr nocapture) nounwind
declare void @__flux_print_i64(i64) nounwind
declare void @__flux_print_newline() nounwind
declare void @__flux_vec_push_grow(ptr nocapture, ptr nocapture, i64, i64, ptr nocapture, i64, i64) nounwind
declare void @__flux_print_u64(i64) nounwind

define i32 @main() {
b0:
  %v1 = alloca [24 x i8], align 8
  %v5 = alloca [24 x i8], align 8
  %v28 = alloca i64, align 8
  %v29 = alloca [24 x i8], align 8
  store ptr null, ptr %v1
  %v3 = getelementptr i8, ptr %v1, i64 8
  store i64 0, ptr %v3
  %v4 = getelementptr i8, ptr %v1, i64 16
  store i64 0, ptr %v4
  call void @llvm.memcpy.p0.p0.i64(ptr %v5, ptr %v1, i64 24, i1 false)
  br label %b1
b1:
  %v55 = phi i64 [ 0, %b0 ], [ %v39, %b3 ]
  %v56 = phi i64 [ 0, %b0 ], [ %v41, %b3 ]
  %v13 = icmp ult i64 %v56, 4000000
  br i1 %v13, label %b2, label %b4
b2:
  %v15 = mul i64 %v56, 3
  %v16 = add i64 %v15, 1
  %v19 = load ptr, ptr %v5
  %v20 = getelementptr i8, ptr %v5, i64 8
  %v21 = load i64, ptr %v20
  %v22 = getelementptr i8, ptr %v5, i64 16
  %v23 = load i64, ptr %v22
  %v24 = icmp ult i64 %v21, %v23
  br i1 %v24, label %b5, label %b6
b3:
  %v41 = add i64 %v56, 1
  br label %b1
b4:
  call void @__flux_print_i64(i64 %v55)
  call void @__flux_print_newline()
  %v43 = getelementptr i8, ptr %v5, i64 8
  %v44 = load i64, ptr %v43
  call void @__flux_print_u64(i64 %v44)
  call void @__flux_print_newline()
  br label %b8
b5:
  %t0 = mul i64 %v21, 8
  %v25 = getelementptr i8, ptr %v19, i64 %t0
  store i64 %v16, ptr %v25
  %v26 = add i64 %v21, 1
  store i64 %v26, ptr %v20
  br label %b7
b6:
  store i64 %v16, ptr %v28
  call void @__flux_vec_push_grow(ptr %v29, ptr %v19, i64 %v21, i64 %v23, ptr %v28, i64 8, i64 8)
  %v30 = load ptr, ptr %v29
  %v31 = getelementptr i8, ptr %v29, i64 8
  %v32 = load i64, ptr %v31
  %v33 = getelementptr i8, ptr %v29, i64 16
  %v34 = load i64, ptr %v33
  store ptr %v30, ptr %v5
  store i64 %v32, ptr %v20
  store i64 %v34, ptr %v22
  br label %b7
b7:
  %v39 = add i64 %v55, %v16
  br label %b3
b8:
  %v47 = load ptr, ptr %v5
  call void @__flux_free(ptr %v47)
  store ptr null, ptr %v5
  store i64 0, ptr %v43
  %v49 = getelementptr i8, ptr %v5, i64 16
  store i64 0, ptr %v49
  br label %b9
b9:
  br label %b10
b10:
  ret i32 0
}


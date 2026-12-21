; FLUX compiler native output (LLVM IR backend)
source_filename = "flux"
target triple = "arm64-apple-macosx14.0.0"

declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)
declare void @__flux_free(ptr nocapture) nounwind
declare void @__flux_print_newline() nounwind
declare noalias ptr @__flux_vec_alloc(i64, i64, i64) nounwind
declare void @__flux_print_i64(i64) nounwind
declare void @__flux_bounds_fail(i64, i64) noreturn cold nounwind
declare void @__flux_vec_push_grow(ptr nocapture, ptr nocapture, i64, i64, ptr nocapture, i64, i64) nounwind

define i32 @main() {
b0:
  %v8 = alloca [24 x i8], align 8
  %v13 = alloca [24 x i8], align 8
  %v30 = alloca i64, align 8
  %v31 = alloca [24 x i8], align 8
  br label %b1
b1:
  %v69 = phi i64 [ 0, %b0 ], [ %v55, %b3 ]
  %v70 = phi i64 [ 0, %b0 ], [ %v67, %b3 ]
  %v7 = icmp ult i64 %v70, 500000
  br i1 %v7, label %b2, label %b4
b2:
  %v10 = call ptr @__flux_vec_alloc(i64 8, i64 8, i64 8)
  store ptr %v10, ptr %v8
  %v11 = getelementptr i8, ptr %v8, i64 8
  store i64 0, ptr %v11
  %v12 = getelementptr i8, ptr %v8, i64 16
  store i64 8, ptr %v12
  call void @llvm.memcpy.p0.p0.i64(ptr %v13, ptr %v8, i64 24, i1 false)
  br label %b5
b3:
  %v67 = add i64 %v70, 1
  br label %b1
b4:
  call void @__flux_print_i64(i64 %v69)
  call void @__flux_print_newline()
  ret i32 0
b5:
  %v74 = phi i64 [ 0, %b2 ], [ %v40, %b10 ]
  %v17 = icmp slt i64 %v74, 8
  br i1 %v17, label %b6, label %b7
b6:
  %v20 = add i64 %v70, %v74
  %v21 = load ptr, ptr %v13
  %v22 = getelementptr i8, ptr %v13, i64 8
  %v23 = load i64, ptr %v22
  %v24 = getelementptr i8, ptr %v13, i64 16
  %v25 = load i64, ptr %v24
  %v26 = icmp ult i64 %v23, %v25
  br i1 %v26, label %b8, label %b9
b7:
  %v42 = load ptr, ptr %v13
  %v43 = getelementptr i8, ptr %v13, i64 8
  %v44 = load i64, ptr %v43
  %v45 = icmp ult i64 0, %v44
  br i1 %v45, label %b11, label %b12
b8:
  %t0 = mul i64 %v23, 8
  %v27 = getelementptr i8, ptr %v21, i64 %t0
  store i64 %v20, ptr %v27
  %v28 = add i64 %v23, 1
  store i64 %v28, ptr %v22
  br label %b10
b9:
  store i64 %v20, ptr %v30
  call void @__flux_vec_push_grow(ptr %v31, ptr %v21, i64 %v23, i64 %v25, ptr %v30, i64 8, i64 8)
  %v32 = load ptr, ptr %v31
  %v33 = getelementptr i8, ptr %v31, i64 8
  %v34 = load i64, ptr %v33
  %v35 = getelementptr i8, ptr %v31, i64 16
  %v36 = load i64, ptr %v35
  store ptr %v32, ptr %v13
  store i64 %v34, ptr %v22
  store i64 %v36, ptr %v24
  br label %b10
b10:
  %v40 = add i64 %v74, 1
  br label %b5
b11:
  %v46 = getelementptr i8, ptr %v42, i64 0
  %v47 = load i64, ptr %v46
  %v48 = load ptr, ptr %v13
  %v50 = load i64, ptr %v43
  %v51 = icmp ult i64 7, %v50
  br i1 %v51, label %b13, label %b14
b12:
  call void @__flux_bounds_fail(i64 0, i64 %v44)
  unreachable
b13:
  %v52 = getelementptr i8, ptr %v48, i64 56
  %v53 = load i64, ptr %v52
  %v54 = add i64 %v47, %v53
  %v55 = add i64 %v69, %v54
  br label %b15
b14:
  call void @__flux_bounds_fail(i64 7, i64 %v50)
  unreachable
b15:
  br label %b16
b16:
  %v63 = load ptr, ptr %v13
  call void @__flux_free(ptr %v63)
  store ptr null, ptr %v13
  store i64 0, ptr %v43
  %v65 = getelementptr i8, ptr %v13, i64 16
  store i64 0, ptr %v65
  br label %b17
b17:
  br label %b3
}


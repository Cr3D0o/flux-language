; FLUX compiler native output (LLVM IR backend)
source_filename = "flux"
target triple = "arm64-apple-macosx14.0.0"

declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)
declare void @__flux_print_newline() nounwind
declare noalias ptr @__flux_task_spawn(ptr nocapture, ptr nocapture, i64, i64) nounwind
declare void @__flux_task_join(ptr nocapture, ptr nocapture) nounwind
declare void @__flux_print_i64(i64) nounwind

define i64 @flux_work(i64 %v0, i64 %v2) {
b0:
  br label %b1
b1:
  %v22 = phi i64 [ %v0, %b0 ], [ %v14, %b2 ]
  %v23 = phi i64 [ 0, %b0 ], [ %v18, %b2 ]
  %v24 = phi i64 [ 0, %b0 ], [ %v20, %b2 ]
  %v10 = icmp slt i64 %v24, %v2
  br i1 %v10, label %b2, label %b3
b2:
  %v12 = mul i64 %v22, 1103515245
  %v13 = add i64 %v12, 12345
  %v14 = and i64 %v13, 2147483647
  %v17 = and i64 %v14, 1023
  %v18 = add i64 %v23, %v17
  %v20 = add i64 %v24, 1
  br label %b1
b3:
  ret i64 %v23
}

define i32 @main() {
b0:
  %v2 = alloca [16 x i8], align 8
  %v5 = alloca [8 x i8], align 8
  %v6 = alloca [8 x i8], align 8
  %v8 = alloca [16 x i8], align 8
  %v11 = alloca [8 x i8], align 8
  %v12 = alloca [8 x i8], align 8
  %v14 = alloca [16 x i8], align 8
  %v17 = alloca [8 x i8], align 8
  %v18 = alloca [8 x i8], align 8
  %v20 = alloca [16 x i8], align 8
  %v23 = alloca [8 x i8], align 8
  %v24 = alloca [8 x i8], align 8
  %v26 = alloca [16 x i8], align 8
  %v29 = alloca [8 x i8], align 8
  %v30 = alloca [8 x i8], align 8
  %v32 = alloca [16 x i8], align 8
  %v35 = alloca [8 x i8], align 8
  %v36 = alloca [8 x i8], align 8
  %v38 = alloca [16 x i8], align 8
  %v41 = alloca [8 x i8], align 8
  %v42 = alloca [8 x i8], align 8
  %v44 = alloca [16 x i8], align 8
  %v47 = alloca [8 x i8], align 8
  %v48 = alloca [8 x i8], align 8
  %v52 = alloca i64, align 8
  %v57 = alloca i64, align 8
  %v62 = alloca i64, align 8
  %v67 = alloca i64, align 8
  %v72 = alloca i64, align 8
  %v77 = alloca i64, align 8
  %v82 = alloca i64, align 8
  %v87 = alloca i64, align 8
  store i64 1, ptr %v2
  %v3 = getelementptr i8, ptr %v2, i64 8
  store i64 4000000, ptr %v3
  %v4 = call ptr @__flux_task_spawn(ptr @flux_spawn_outline_162, ptr %v2, i64 16, i64 8)
  store ptr %v4, ptr %v5
  call void @llvm.memcpy.p0.p0.i64(ptr %v6, ptr %v5, i64 8, i1 false)
  store i64 2, ptr %v8
  %v9 = getelementptr i8, ptr %v8, i64 8
  store i64 4000000, ptr %v9
  %v10 = call ptr @__flux_task_spawn(ptr @flux_spawn_outline_167, ptr %v8, i64 16, i64 8)
  store ptr %v10, ptr %v11
  call void @llvm.memcpy.p0.p0.i64(ptr %v12, ptr %v11, i64 8, i1 false)
  store i64 3, ptr %v14
  %v15 = getelementptr i8, ptr %v14, i64 8
  store i64 4000000, ptr %v15
  %v16 = call ptr @__flux_task_spawn(ptr @flux_spawn_outline_172, ptr %v14, i64 16, i64 8)
  store ptr %v16, ptr %v17
  call void @llvm.memcpy.p0.p0.i64(ptr %v18, ptr %v17, i64 8, i1 false)
  store i64 4, ptr %v20
  %v21 = getelementptr i8, ptr %v20, i64 8
  store i64 4000000, ptr %v21
  %v22 = call ptr @__flux_task_spawn(ptr @flux_spawn_outline_177, ptr %v20, i64 16, i64 8)
  store ptr %v22, ptr %v23
  call void @llvm.memcpy.p0.p0.i64(ptr %v24, ptr %v23, i64 8, i1 false)
  store i64 5, ptr %v26
  %v27 = getelementptr i8, ptr %v26, i64 8
  store i64 4000000, ptr %v27
  %v28 = call ptr @__flux_task_spawn(ptr @flux_spawn_outline_182, ptr %v26, i64 16, i64 8)
  store ptr %v28, ptr %v29
  call void @llvm.memcpy.p0.p0.i64(ptr %v30, ptr %v29, i64 8, i1 false)
  store i64 6, ptr %v32
  %v33 = getelementptr i8, ptr %v32, i64 8
  store i64 4000000, ptr %v33
  %v34 = call ptr @__flux_task_spawn(ptr @flux_spawn_outline_187, ptr %v32, i64 16, i64 8)
  store ptr %v34, ptr %v35
  call void @llvm.memcpy.p0.p0.i64(ptr %v36, ptr %v35, i64 8, i1 false)
  store i64 7, ptr %v38
  %v39 = getelementptr i8, ptr %v38, i64 8
  store i64 4000000, ptr %v39
  %v40 = call ptr @__flux_task_spawn(ptr @flux_spawn_outline_192, ptr %v38, i64 16, i64 8)
  store ptr %v40, ptr %v41
  call void @llvm.memcpy.p0.p0.i64(ptr %v42, ptr %v41, i64 8, i1 false)
  store i64 8, ptr %v44
  %v45 = getelementptr i8, ptr %v44, i64 8
  store i64 4000000, ptr %v45
  %v46 = call ptr @__flux_task_spawn(ptr @flux_spawn_outline_197, ptr %v44, i64 16, i64 8)
  store ptr %v46, ptr %v47
  call void @llvm.memcpy.p0.p0.i64(ptr %v48, ptr %v47, i64 8, i1 false)
  %v51 = load ptr, ptr %v6
  store i64 0, ptr %v52
  call void @__flux_task_join(ptr %v51, ptr %v52)
  %v53 = load i64, ptr %v52
  %v56 = load ptr, ptr %v12
  store i64 0, ptr %v57
  call void @__flux_task_join(ptr %v56, ptr %v57)
  %v58 = load i64, ptr %v57
  %v59 = add i64 %v53, %v58
  %v61 = load ptr, ptr %v18
  store i64 0, ptr %v62
  call void @__flux_task_join(ptr %v61, ptr %v62)
  %v63 = load i64, ptr %v62
  %v64 = add i64 %v59, %v63
  %v66 = load ptr, ptr %v24
  store i64 0, ptr %v67
  call void @__flux_task_join(ptr %v66, ptr %v67)
  %v68 = load i64, ptr %v67
  %v69 = add i64 %v64, %v68
  %v71 = load ptr, ptr %v30
  store i64 0, ptr %v72
  call void @__flux_task_join(ptr %v71, ptr %v72)
  %v73 = load i64, ptr %v72
  %v74 = add i64 %v69, %v73
  %v76 = load ptr, ptr %v36
  store i64 0, ptr %v77
  call void @__flux_task_join(ptr %v76, ptr %v77)
  %v78 = load i64, ptr %v77
  %v79 = add i64 %v74, %v78
  %v81 = load ptr, ptr %v42
  store i64 0, ptr %v82
  call void @__flux_task_join(ptr %v81, ptr %v82)
  %v83 = load i64, ptr %v82
  %v84 = add i64 %v79, %v83
  %v86 = load ptr, ptr %v48
  store i64 0, ptr %v87
  call void @__flux_task_join(ptr %v86, ptr %v87)
  %v88 = load i64, ptr %v87
  %v89 = add i64 %v84, %v88
  call void @__flux_print_i64(i64 %v89)
  call void @__flux_print_newline()
  ret i32 0
}

define void @flux_spawn_outline_162(ptr %v0, ptr %v1) {
b0:
  %v2 = load i64, ptr %v0
  %v3 = getelementptr i8, ptr %v0, i64 8
  %v4 = load i64, ptr %v3
  %v5 = call i64 @flux_work(i64 %v2, i64 %v4)
  store i64 %v5, ptr %v1
  ret void
}

define void @flux_spawn_outline_167(ptr %v0, ptr %v1) {
b0:
  %v2 = load i64, ptr %v0
  %v3 = getelementptr i8, ptr %v0, i64 8
  %v4 = load i64, ptr %v3
  %v5 = call i64 @flux_work(i64 %v2, i64 %v4)
  store i64 %v5, ptr %v1
  ret void
}

define void @flux_spawn_outline_172(ptr %v0, ptr %v1) {
b0:
  %v2 = load i64, ptr %v0
  %v3 = getelementptr i8, ptr %v0, i64 8
  %v4 = load i64, ptr %v3
  %v5 = call i64 @flux_work(i64 %v2, i64 %v4)
  store i64 %v5, ptr %v1
  ret void
}

define void @flux_spawn_outline_177(ptr %v0, ptr %v1) {
b0:
  %v2 = load i64, ptr %v0
  %v3 = getelementptr i8, ptr %v0, i64 8
  %v4 = load i64, ptr %v3
  %v5 = call i64 @flux_work(i64 %v2, i64 %v4)
  store i64 %v5, ptr %v1
  ret void
}

define void @flux_spawn_outline_182(ptr %v0, ptr %v1) {
b0:
  %v2 = load i64, ptr %v0
  %v3 = getelementptr i8, ptr %v0, i64 8
  %v4 = load i64, ptr %v3
  %v5 = call i64 @flux_work(i64 %v2, i64 %v4)
  store i64 %v5, ptr %v1
  ret void
}

define void @flux_spawn_outline_187(ptr %v0, ptr %v1) {
b0:
  %v2 = load i64, ptr %v0
  %v3 = getelementptr i8, ptr %v0, i64 8
  %v4 = load i64, ptr %v3
  %v5 = call i64 @flux_work(i64 %v2, i64 %v4)
  store i64 %v5, ptr %v1
  ret void
}

define void @flux_spawn_outline_192(ptr %v0, ptr %v1) {
b0:
  %v2 = load i64, ptr %v0
  %v3 = getelementptr i8, ptr %v0, i64 8
  %v4 = load i64, ptr %v3
  %v5 = call i64 @flux_work(i64 %v2, i64 %v4)
  store i64 %v5, ptr %v1
  ret void
}

define void @flux_spawn_outline_197(ptr %v0, ptr %v1) {
b0:
  %v2 = load i64, ptr %v0
  %v3 = getelementptr i8, ptr %v0, i64 8
  %v4 = load i64, ptr %v3
  %v5 = call i64 @flux_work(i64 %v2, i64 %v4)
  store i64 %v5, ptr %v1
  ret void
}


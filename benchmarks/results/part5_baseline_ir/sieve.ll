; FLUX compiler native output (LLVM IR backend)
source_filename = "flux"
target triple = "arm64-apple-macosx14.0.0"

declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)
declare void @__flux_print_newline() nounwind
declare void @__flux_bounds_fail(i64, i64) noreturn cold nounwind
declare void @__flux_vec_push_grow(ptr nocapture, ptr nocapture, i64, i64, ptr nocapture, i64, i64) nounwind
declare void @__flux_free(ptr nocapture) nounwind
declare void @__flux_print_i64(i64) nounwind
declare noalias ptr @__flux_vec_alloc(i64, i64, i64) nounwind

define i32 @main() {
b0:
  %v2 = alloca [24 x i8], align 8
  %v7 = alloca [24 x i8], align 8
  %v24 = alloca i32, align 4
  %v25 = alloca [24 x i8], align 8
  %v4 = call ptr @__flux_vec_alloc(i64 5000000, i64 4, i64 4)
  store ptr %v4, ptr %v2
  %v5 = getelementptr i8, ptr %v2, i64 8
  store i64 0, ptr %v5
  %v6 = getelementptr i8, ptr %v2, i64 16
  store i64 5000000, ptr %v6
  call void @llvm.memcpy.p0.p0.i64(ptr %v7, ptr %v2, i64 24, i1 false)
  br label %b1
b1:
  %v107 = phi i64 [ 0, %b0 ], [ %v34, %b3 ]
  %v14 = icmp ult i64 %v107, 5000000
  br i1 %v14, label %b2, label %b4
b2:
  %v15 = load ptr, ptr %v7
  %v16 = getelementptr i8, ptr %v7, i64 8
  %v17 = load i64, ptr %v16
  %v18 = getelementptr i8, ptr %v7, i64 16
  %v19 = load i64, ptr %v18
  %v20 = icmp ult i64 %v17, %v19
  br i1 %v20, label %b5, label %b6
b3:
  %v34 = add i64 %v107, 1
  br label %b1
b4:
  %v35 = load ptr, ptr %v7
  %v36 = getelementptr i8, ptr %v7, i64 8
  %v37 = load i64, ptr %v36
  %v38 = icmp ult i64 0, %v37
  br i1 %v38, label %b8, label %b9
b5:
  %t0 = mul i64 %v17, 4
  %v21 = getelementptr i8, ptr %v15, i64 %t0
  store i32 1, ptr %v21
  %v22 = add i64 %v17, 1
  store i64 %v22, ptr %v16
  br label %b7
b6:
  store i32 1, ptr %v24
  call void @__flux_vec_push_grow(ptr %v25, ptr %v15, i64 %v17, i64 %v19, ptr %v24, i64 4, i64 4)
  %v26 = load ptr, ptr %v25
  %v27 = getelementptr i8, ptr %v25, i64 8
  %v28 = load i64, ptr %v27
  %v29 = getelementptr i8, ptr %v25, i64 16
  %v30 = load i64, ptr %v29
  store ptr %v26, ptr %v7
  store i64 %v28, ptr %v16
  store i64 %v30, ptr %v18
  br label %b7
b7:
  br label %b3
b8:
  %v39 = getelementptr i8, ptr %v35, i64 0
  store i32 0, ptr %v39
  %v40 = load ptr, ptr %v7
  %v42 = load i64, ptr %v36
  %v43 = icmp ult i64 1, %v42
  br i1 %v43, label %b10, label %b11
b9:
  call void @__flux_bounds_fail(i64 0, i64 %v37)
  unreachable
b10:
  %v44 = getelementptr i8, ptr %v40, i64 4
  store i32 0, ptr %v44
  br label %b12
b11:
  call void @__flux_bounds_fail(i64 1, i64 %v42)
  unreachable
b12:
  %v108 = phi i64 [ 2, %b10 ], [ %v76, %b19 ]
  %v48 = mul i64 %v108, %v108
  %v50 = icmp ult i64 %v48, 5000000
  br i1 %v50, label %b13, label %b14
b13:
  %v51 = load ptr, ptr %v7
  %v53 = load i64, ptr %v36
  %v55 = icmp ult i64 %v108, %v53
  br i1 %v55, label %b15, label %b16
b14:
  br label %b25
b15:
  %t1 = mul i64 %v108, 4
  %v56 = getelementptr i8, ptr %v51, i64 %t1
  %v57 = load i32, ptr %v56
  %v58 = icmp ne i32 %v57, 0
  br i1 %v58, label %b17, label %b18
b16:
  call void @__flux_bounds_fail(i64 %v108, i64 %v53)
  unreachable
b17:
  %v121 = getelementptr i8, ptr %v7, i64 8
  %v122 = load i64, ptr %v121
  %v123 = icmp ule i64 5000000, %v122
  br i1 %v123, label %b34, label %b20
b18:
  br label %b19
b19:
  %v76 = add i64 %v108, 1
  br label %b12
b20:
  %v111 = phi i64 [ %v48, %b17 ], [ %v74, %b23 ]
  %v65 = icmp ult i64 %v111, 5000000
  br i1 %v65, label %b21, label %b22
b21:
  %v66 = load ptr, ptr %v7
  %v68 = load i64, ptr %v36
  %v70 = icmp ult i64 %v111, %v68
  br i1 %v70, label %b23, label %b24
b22:
  br label %b19
b23:
  %t2 = mul i64 %v111, 4
  %v71 = getelementptr i8, ptr %v66, i64 %t2
  store i32 0, ptr %v71
  %v74 = add i64 %v111, %v108
  br label %b20
b24:
  call void @__flux_bounds_fail(i64 %v111, i64 %v68)
  unreachable
b25:
  %v112 = phi i64 [ 0, %b14 ], [ %v93, %b27 ]
  %v113 = phi i64 [ 0, %b14 ], [ %v95, %b27 ]
  %v83 = icmp ult i64 %v113, 5000000
  br i1 %v83, label %b26, label %b28
b26:
  %v85 = load ptr, ptr %v7
  %v87 = load i64, ptr %v36
  %v89 = icmp ult i64 %v113, %v87
  br i1 %v89, label %b29, label %b30
b27:
  %v95 = add i64 %v113, 1
  br label %b25
b28:
  call void @__flux_print_i64(i64 %v112)
  call void @__flux_print_newline()
  br label %b31
b29:
  %t3 = mul i64 %v113, 4
  %v90 = getelementptr i8, ptr %v85, i64 %t3
  %v91 = load i32, ptr %v90
  %v92 = sext i32 %v91 to i64
  %v93 = add i64 %v112, %v92
  br label %b27
b30:
  call void @__flux_bounds_fail(i64 %v113, i64 %v87)
  unreachable
b31:
  %v99 = load ptr, ptr %v7
  call void @__flux_free(ptr %v99)
  store ptr null, ptr %v7
  store i64 0, ptr %v36
  %v101 = getelementptr i8, ptr %v7, i64 16
  store i64 0, ptr %v101
  br label %b32
b32:
  br label %b33
b33:
  ret i32 0
b34:
  %v114 = phi i64 [ %v48, %b17 ], [ %v120, %b36 ]
  %v115 = icmp ult i64 %v114, 5000000
  br i1 %v115, label %b35, label %b22
b35:
  %v116 = load ptr, ptr %v7
  %v117 = load i64, ptr %v36
  br label %b36
b36:
  %t4 = mul i64 %v114, 4
  %v119 = getelementptr i8, ptr %v116, i64 %t4
  store i32 0, ptr %v119
  %v120 = add i64 %v114, %v108
  br label %b34
}


; FLUX compiler native output (LLVM IR backend)
source_filename = "flux"
target triple = "arm64-apple-macosx14.0.0"

declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)
declare noalias ptr @__flux_vec_alloc(i64, i64, i64) nounwind
declare void @__flux_print_newline() nounwind
declare void @__flux_vec_push_grow(ptr nocapture, ptr nocapture, i64, i64, ptr nocapture, i64, i64) nounwind
declare void @__flux_bounds_fail(i64, i64) noreturn cold nounwind
declare void @__flux_print_i64(i64) nounwind
declare void @__flux_free(ptr nocapture) nounwind

define i32 @main() {
b0:
  %v6 = alloca [24 x i8], align 8
  %v11 = alloca [24 x i8], align 8
  %v14 = alloca [24 x i8], align 8
  %v19 = alloca [24 x i8], align 8
  %v22 = alloca [24 x i8], align 8
  %v27 = alloca [24 x i8], align 8
  %v51 = alloca double, align 8
  %v52 = alloca [24 x i8], align 8
  %v76 = alloca double, align 8
  %v77 = alloca [24 x i8], align 8
  %v94 = alloca double, align 8
  %v95 = alloca [24 x i8], align 8
  %v8 = call ptr @__flux_vec_alloc(i64 65536, i64 8, i64 8)
  store ptr %v8, ptr %v6
  %v9 = getelementptr i8, ptr %v6, i64 8
  store i64 0, ptr %v9
  %v10 = getelementptr i8, ptr %v6, i64 16
  store i64 65536, ptr %v10
  call void @llvm.memcpy.p0.p0.i64(ptr %v11, ptr %v6, i64 24, i1 false)
  %v16 = call ptr @__flux_vec_alloc(i64 65536, i64 8, i64 8)
  store ptr %v16, ptr %v14
  %v17 = getelementptr i8, ptr %v14, i64 8
  store i64 0, ptr %v17
  %v18 = getelementptr i8, ptr %v14, i64 16
  store i64 65536, ptr %v18
  call void @llvm.memcpy.p0.p0.i64(ptr %v19, ptr %v14, i64 24, i1 false)
  %v24 = call ptr @__flux_vec_alloc(i64 65536, i64 8, i64 8)
  store ptr %v24, ptr %v22
  %v25 = getelementptr i8, ptr %v22, i64 8
  store i64 0, ptr %v25
  %v26 = getelementptr i8, ptr %v22, i64 16
  store i64 65536, ptr %v26
  call void @llvm.memcpy.p0.p0.i64(ptr %v27, ptr %v22, i64 24, i1 false)
  br label %b1
b1:
  %v208 = phi i64 [ 0, %b0 ], [ %v104, %b3 ]
  %v34 = icmp ult i64 %v208, 65536
  br i1 %v34, label %b2, label %b4
b2:
  %v36 = mul i64 %v208, 17
  %v37 = add i64 %v36, 3
  br label %b5
b3:
  %v104 = add i64 %v208, 1
  br label %b1
b4:
  br label %b16
b5:
  %v39 = urem i64 %v37, 100
  %v40 = uitofp i64 %v39 to double
  %v41 = fmul double %v40, 0x3F847AE147AE147B
  %v42 = load ptr, ptr %v11
  %v43 = getelementptr i8, ptr %v11, i64 8
  %v44 = load i64, ptr %v43
  %v45 = getelementptr i8, ptr %v11, i64 16
  %v46 = load i64, ptr %v45
  %v47 = icmp ult i64 %v44, %v46
  br i1 %v47, label %b6, label %b7
b6:
  %t0 = mul i64 %v44, 8
  %v48 = getelementptr i8, ptr %v42, i64 %t0
  store double %v41, ptr %v48
  %v49 = add i64 %v44, 1
  store i64 %v49, ptr %v43
  br label %b8
b7:
  store double %v41, ptr %v51
  call void @__flux_vec_push_grow(ptr %v52, ptr %v42, i64 %v44, i64 %v46, ptr %v51, i64 8, i64 8)
  %v53 = load ptr, ptr %v52
  %v54 = getelementptr i8, ptr %v52, i64 8
  %v55 = load i64, ptr %v54
  %v56 = getelementptr i8, ptr %v52, i64 16
  %v57 = load i64, ptr %v56
  store ptr %v53, ptr %v11
  store i64 %v55, ptr %v43
  store i64 %v57, ptr %v45
  br label %b8
b8:
  %v61 = mul i64 %v208, 31
  %v62 = add i64 %v61, 7
  br label %b9
b9:
  %v64 = urem i64 %v62, 100
  %v65 = uitofp i64 %v64 to double
  %v66 = fmul double %v65, 0x3F847AE147AE147B
  %v67 = load ptr, ptr %v19
  %v68 = getelementptr i8, ptr %v19, i64 8
  %v69 = load i64, ptr %v68
  %v70 = getelementptr i8, ptr %v19, i64 16
  %v71 = load i64, ptr %v70
  %v72 = icmp ult i64 %v69, %v71
  br i1 %v72, label %b10, label %b11
b10:
  %t1 = mul i64 %v69, 8
  %v73 = getelementptr i8, ptr %v67, i64 %t1
  store double %v66, ptr %v73
  %v74 = add i64 %v69, 1
  store i64 %v74, ptr %v68
  br label %b12
b11:
  store double %v66, ptr %v76
  call void @__flux_vec_push_grow(ptr %v77, ptr %v67, i64 %v69, i64 %v71, ptr %v76, i64 8, i64 8)
  %v78 = load ptr, ptr %v77
  %v79 = getelementptr i8, ptr %v77, i64 8
  %v80 = load i64, ptr %v79
  %v81 = getelementptr i8, ptr %v77, i64 16
  %v82 = load i64, ptr %v81
  store ptr %v78, ptr %v19
  store i64 %v80, ptr %v68
  store i64 %v82, ptr %v70
  br label %b12
b12:
  %v85 = load ptr, ptr %v27
  %v86 = getelementptr i8, ptr %v27, i64 8
  %v87 = load i64, ptr %v86
  %v88 = getelementptr i8, ptr %v27, i64 16
  %v89 = load i64, ptr %v88
  %v90 = icmp ult i64 %v87, %v89
  br i1 %v90, label %b13, label %b14
b13:
  %t2 = mul i64 %v87, 8
  %v91 = getelementptr i8, ptr %v85, i64 %t2
  store double 0x0000000000000000, ptr %v91
  %v92 = add i64 %v87, 1
  store i64 %v92, ptr %v86
  br label %b15
b14:
  store double 0x0000000000000000, ptr %v94
  call void @__flux_vec_push_grow(ptr %v95, ptr %v85, i64 %v87, i64 %v89, ptr %v94, i64 8, i64 8)
  %v96 = load ptr, ptr %v95
  %v97 = getelementptr i8, ptr %v95, i64 8
  %v98 = load i64, ptr %v97
  %v99 = getelementptr i8, ptr %v95, i64 16
  %v100 = load i64, ptr %v99
  store ptr %v96, ptr %v27
  store i64 %v98, ptr %v86
  store i64 %v100, ptr %v88
  br label %b15
b15:
  br label %b3
b16:
  %v209 = phi i64 [ 0, %b4 ], [ %v167, %b18 ]
  %v110 = icmp ult i64 %v209, 256
  br i1 %v110, label %b17, label %b19
b17:
  %v113 = mul i64 %v209, 256
  br label %b20
b18:
  %v167 = add i64 %v209, 1
  br label %b16
b19:
  %v168 = load ptr, ptr %v27
  %v169 = getelementptr i8, ptr %v27, i64 8
  %v170 = load i64, ptr %v169
  %v171 = icmp ult i64 0, %v170
  br i1 %v171, label %b34, label %b35
b20:
  %v212 = phi i64 [ 0, %b17 ], [ %v165, %b22 ]
  %v120 = icmp ult i64 %v212, 256
  br i1 %v120, label %b21, label %b23
b21:
  %v121 = load ptr, ptr %v11
  %v122 = getelementptr i8, ptr %v11, i64 8
  %v123 = load i64, ptr %v122
  %v126 = add i64 %v113, %v212
  %v127 = icmp ult i64 %v126, %v123
  br i1 %v127, label %b24, label %b25
b22:
  %v165 = add i64 %v212, 1
  br label %b20
b23:
  br label %b18
b24:
  %t3 = mul i64 %v126, 8
  %v128 = getelementptr i8, ptr %v121, i64 %t3
  %v129 = load double, ptr %v128
  %v133 = mul i64 %v212, 256
  %v240 = getelementptr i8, ptr %v27, i64 8
  %v241 = load i64, ptr %v240
  %v242 = add i64 %v113, 256
  %v243 = icmp uge i64 %v242, %v113
  %v244 = icmp ule i64 %v242, %v241
  %v245 = and i1 %v243, %v244
  %v246 = getelementptr i8, ptr %v19, i64 8
  %v247 = load i64, ptr %v246
  %v248 = add i64 %v133, 256
  %v249 = icmp uge i64 %v248, %v133
  %v250 = icmp ule i64 %v248, %v247
  %v251 = and i1 %v249, %v250
  %v252 = and i1 %v245, %v251
  br i1 %v252, label %b45, label %b26
b25:
  call void @__flux_bounds_fail(i64 %v126, i64 %v123)
  unreachable
b26:
  %v220 = phi i64 [ 0, %b24 ], [ %v163, %b28 ]
  %v140 = icmp ult i64 %v220, 256
  br i1 %v140, label %b27, label %b29
b27:
  %v141 = load ptr, ptr %v27
  %v142 = getelementptr i8, ptr %v27, i64 8
  %v143 = load i64, ptr %v142
  %v146 = add i64 %v113, %v220
  %v147 = icmp ult i64 %v146, %v143
  br i1 %v147, label %b30, label %b31
b28:
  %v163 = add i64 %v220, 1
  br label %b26
b29:
  br label %b22
b30:
  %t4 = mul i64 %v146, 8
  %v148 = getelementptr i8, ptr %v141, i64 %t4
  %v149 = load double, ptr %v148
  %v151 = load ptr, ptr %v19
  %v152 = getelementptr i8, ptr %v19, i64 8
  %v153 = load i64, ptr %v152
  %v156 = add i64 %v133, %v220
  %v157 = icmp ult i64 %v156, %v153
  br i1 %v157, label %b32, label %b33
b31:
  call void @__flux_bounds_fail(i64 %v146, i64 %v143)
  unreachable
b32:
  %t5 = mul i64 %v156, 8
  %v158 = getelementptr i8, ptr %v151, i64 %t5
  %v159 = load double, ptr %v158
  %v160 = fmul double %v129, %v159
  %v161 = fadd double %v149, %v160
  store double %v161, ptr %v148
  br label %b28
b33:
  call void @__flux_bounds_fail(i64 %v156, i64 %v153)
  unreachable
b34:
  %v172 = getelementptr i8, ptr %v168, i64 0
  %v173 = load double, ptr %v172
  %v174 = fmul double %v173, 0x412E848000000000
  %v175 = fptosi double %v174 to i64
  call void @__flux_print_i64(i64 %v175)
  call void @__flux_print_newline()
  br label %b36
b35:
  call void @__flux_bounds_fail(i64 0, i64 %v170)
  unreachable
b36:
  %v180 = load ptr, ptr %v27
  call void @__flux_free(ptr %v180)
  store ptr null, ptr %v27
  store i64 0, ptr %v169
  %v182 = getelementptr i8, ptr %v27, i64 16
  store i64 0, ptr %v182
  br label %b37
b37:
  br label %b38
b38:
  br label %b39
b39:
  %v190 = load ptr, ptr %v19
  call void @__flux_free(ptr %v190)
  store ptr null, ptr %v19
  %v191 = getelementptr i8, ptr %v19, i64 8
  store i64 0, ptr %v191
  %v192 = getelementptr i8, ptr %v19, i64 16
  store i64 0, ptr %v192
  br label %b40
b40:
  br label %b41
b41:
  br label %b42
b42:
  %v200 = load ptr, ptr %v11
  call void @__flux_free(ptr %v200)
  store ptr null, ptr %v11
  %v201 = getelementptr i8, ptr %v11, i64 8
  store i64 0, ptr %v201
  %v202 = getelementptr i8, ptr %v11, i64 16
  store i64 0, ptr %v202
  br label %b43
b43:
  br label %b44
b44:
  ret i32 0
b45:
  %v221 = phi i64 [ 0, %b24 ], [ %v228, %b47 ]
  %v222 = icmp ult i64 %v221, 256
  br i1 %v222, label %b46, label %b29
b46:
  %v223 = load ptr, ptr %v27
  %v224 = getelementptr i8, ptr %v27, i64 8
  %v225 = load i64, ptr %v224
  %v226 = add i64 %v113, %v221
  br label %b48
b47:
  %v228 = add i64 %v221, 1
  br label %b45
b48:
  %t6 = mul i64 %v226, 8
  %v229 = getelementptr i8, ptr %v223, i64 %t6
  %v230 = load double, ptr %v229
  %v231 = load ptr, ptr %v19
  %v232 = getelementptr i8, ptr %v19, i64 8
  %v233 = load i64, ptr %v232
  %v234 = add i64 %v133, %v221
  br label %b49
b49:
  %t7 = mul i64 %v234, 8
  %v236 = getelementptr i8, ptr %v231, i64 %t7
  %v237 = load double, ptr %v236
  %v238 = fmul double %v129, %v237
  %v239 = fadd double %v230, %v238
  store double %v239, ptr %v229
  br label %b47
}


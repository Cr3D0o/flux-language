; FLUX compiler native output (LLVM IR backend)
source_filename = "flux"
target triple = "arm64-apple-macosx14.0.0"

declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)
declare void @__flux_bounds_fail(i64, i64) noreturn cold nounwind
declare noalias ptr @__flux_vec_alloc(i64, i64, i64) nounwind
declare void @__flux_vec_push_grow(ptr nocapture, ptr nocapture, i64, i64, ptr nocapture, i64, i64) nounwind
declare void @__flux_print_newline() nounwind
declare void @__flux_free(ptr nocapture) nounwind
declare void @__flux_print_i64(i64) nounwind

define i32 @main() {
b0:
  %v3 = alloca [24 x i8], align 8
  %v8 = alloca [24 x i8], align 8
  %v11 = alloca [24 x i8], align 8
  %v16 = alloca [24 x i8], align 8
  %v19 = alloca [24 x i8], align 8
  %v24 = alloca [24 x i8], align 8
  %v46 = alloca double, align 8
  %v47 = alloca [24 x i8], align 8
  %v64 = alloca double, align 8
  %v65 = alloca [24 x i8], align 8
  %v82 = alloca double, align 8
  %v83 = alloca [24 x i8], align 8
  %v5 = call ptr @__flux_vec_alloc(i64 4000000, i64 8, i64 8)
  store ptr %v5, ptr %v3
  %v6 = getelementptr i8, ptr %v3, i64 8
  store i64 0, ptr %v6
  %v7 = getelementptr i8, ptr %v3, i64 16
  store i64 4000000, ptr %v7
  call void @llvm.memcpy.p0.p0.i64(ptr %v8, ptr %v3, i64 24, i1 false)
  %v13 = call ptr @__flux_vec_alloc(i64 4000000, i64 8, i64 8)
  store ptr %v13, ptr %v11
  %v14 = getelementptr i8, ptr %v11, i64 8
  store i64 0, ptr %v14
  %v15 = getelementptr i8, ptr %v11, i64 16
  store i64 4000000, ptr %v15
  call void @llvm.memcpy.p0.p0.i64(ptr %v16, ptr %v11, i64 24, i1 false)
  %v21 = call ptr @__flux_vec_alloc(i64 4000000, i64 8, i64 8)
  store ptr %v21, ptr %v19
  %v22 = getelementptr i8, ptr %v19, i64 8
  store i64 0, ptr %v22
  %v23 = getelementptr i8, ptr %v19, i64 16
  store i64 4000000, ptr %v23
  call void @llvm.memcpy.p0.p0.i64(ptr %v24, ptr %v19, i64 24, i1 false)
  br label %b1
b1:
  %v180 = phi i64 [ 0, %b0 ], [ %v92, %b3 ]
  %v31 = icmp ult i64 %v180, 4000000
  br i1 %v31, label %b2, label %b4
b2:
  br label %b5
b3:
  %v92 = add i64 %v180, 1
  br label %b1
b4:
  br label %b15
b5:
  %v34 = urem i64 %v180, 1024
  %v35 = uitofp i64 %v34 to double
  %v36 = fmul double %v35, 0x3FE0000000000000
  %v37 = load ptr, ptr %v8
  %v38 = getelementptr i8, ptr %v8, i64 8
  %v39 = load i64, ptr %v38
  %v40 = getelementptr i8, ptr %v8, i64 16
  %v41 = load i64, ptr %v40
  %v42 = icmp ult i64 %v39, %v41
  br i1 %v42, label %b6, label %b7
b6:
  %t0 = mul i64 %v39, 8
  %v43 = getelementptr i8, ptr %v37, i64 %t0
  store double %v36, ptr %v43
  %v44 = add i64 %v39, 1
  store i64 %v44, ptr %v38
  br label %b8
b7:
  store double %v36, ptr %v46
  call void @__flux_vec_push_grow(ptr %v47, ptr %v37, i64 %v39, i64 %v41, ptr %v46, i64 8, i64 8)
  %v48 = load ptr, ptr %v47
  %v49 = getelementptr i8, ptr %v47, i64 8
  %v50 = load i64, ptr %v49
  %v51 = getelementptr i8, ptr %v47, i64 16
  %v52 = load i64, ptr %v51
  store ptr %v48, ptr %v8
  store i64 %v50, ptr %v38
  store i64 %v52, ptr %v40
  br label %b8
b8:
  %v55 = load ptr, ptr %v16
  %v56 = getelementptr i8, ptr %v16, i64 8
  %v57 = load i64, ptr %v56
  %v58 = getelementptr i8, ptr %v16, i64 16
  %v59 = load i64, ptr %v58
  %v60 = icmp ult i64 %v57, %v59
  br i1 %v60, label %b9, label %b10
b9:
  %t1 = mul i64 %v57, 8
  %v61 = getelementptr i8, ptr %v55, i64 %t1
  store double 0x3FF0000000000000, ptr %v61
  %v62 = add i64 %v57, 1
  store i64 %v62, ptr %v56
  br label %b11
b10:
  store double 0x3FF0000000000000, ptr %v64
  call void @__flux_vec_push_grow(ptr %v65, ptr %v55, i64 %v57, i64 %v59, ptr %v64, i64 8, i64 8)
  %v66 = load ptr, ptr %v65
  %v67 = getelementptr i8, ptr %v65, i64 8
  %v68 = load i64, ptr %v67
  %v69 = getelementptr i8, ptr %v65, i64 16
  %v70 = load i64, ptr %v69
  store ptr %v66, ptr %v16
  store i64 %v68, ptr %v56
  store i64 %v70, ptr %v58
  br label %b11
b11:
  %v73 = load ptr, ptr %v24
  %v74 = getelementptr i8, ptr %v24, i64 8
  %v75 = load i64, ptr %v74
  %v76 = getelementptr i8, ptr %v24, i64 16
  %v77 = load i64, ptr %v76
  %v78 = icmp ult i64 %v75, %v77
  br i1 %v78, label %b12, label %b13
b12:
  %t2 = mul i64 %v75, 8
  %v79 = getelementptr i8, ptr %v73, i64 %t2
  store double 0x0000000000000000, ptr %v79
  %v80 = add i64 %v75, 1
  store i64 %v80, ptr %v74
  br label %b14
b13:
  store double 0x0000000000000000, ptr %v82
  call void @__flux_vec_push_grow(ptr %v83, ptr %v73, i64 %v75, i64 %v77, ptr %v82, i64 8, i64 8)
  %v84 = load ptr, ptr %v83
  %v85 = getelementptr i8, ptr %v83, i64 8
  %v86 = load i64, ptr %v85
  %v87 = getelementptr i8, ptr %v83, i64 16
  %v88 = load i64, ptr %v87
  store ptr %v84, ptr %v24
  store i64 %v86, ptr %v74
  store i64 %v88, ptr %v76
  br label %b14
b14:
  br label %b3
b15:
  %v181 = phi i64 [ 0, %b4 ], [ %v133, %b17 ]
  %v98 = icmp ult i64 %v181, 10
  br i1 %v98, label %b16, label %b18
b16:
  %v208 = getelementptr i8, ptr %v24, i64 8
  %v209 = load i64, ptr %v208
  %v210 = icmp ule i64 4000000, %v209
  %v211 = getelementptr i8, ptr %v8, i64 8
  %v212 = load i64, ptr %v211
  %v213 = icmp ule i64 4000000, %v212
  %v214 = and i1 %v210, %v213
  %v215 = getelementptr i8, ptr %v16, i64 8
  %v216 = load i64, ptr %v215
  %v217 = icmp ule i64 4000000, %v216
  %v218 = and i1 %v214, %v217
  br i1 %v218, label %b42, label %b19
b17:
  %v133 = add i64 %v181, 1
  br label %b15
b18:
  %v134 = load ptr, ptr %v24
  %v135 = getelementptr i8, ptr %v24, i64 8
  %v136 = load i64, ptr %v135
  %v137 = icmp ult i64 0, %v136
  br i1 %v137, label %b29, label %b30
b19:
  %v184 = phi i64 [ 0, %b16 ], [ %v131, %b21 ]
  %v106 = icmp ult i64 %v184, 4000000
  br i1 %v106, label %b20, label %b22
b20:
  %v107 = load ptr, ptr %v24
  %v108 = getelementptr i8, ptr %v24, i64 8
  %v109 = load i64, ptr %v108
  %v111 = icmp ult i64 %v184, %v109
  br i1 %v111, label %b23, label %b24
b21:
  %v131 = add i64 %v184, 1
  br label %b19
b22:
  br label %b17
b23:
  %t3 = mul i64 %v184, 8
  %v112 = getelementptr i8, ptr %v107, i64 %t3
  %v113 = load double, ptr %v112
  %v114 = load ptr, ptr %v8
  %v115 = getelementptr i8, ptr %v8, i64 8
  %v116 = load i64, ptr %v115
  %v118 = icmp ult i64 %v184, %v116
  br i1 %v118, label %b25, label %b26
b24:
  call void @__flux_bounds_fail(i64 %v184, i64 %v109)
  unreachable
b25:
  %t4 = mul i64 %v184, 8
  %v119 = getelementptr i8, ptr %v114, i64 %t4
  %v120 = load double, ptr %v119
  %v121 = load ptr, ptr %v16
  %v122 = getelementptr i8, ptr %v16, i64 8
  %v123 = load i64, ptr %v122
  %v125 = icmp ult i64 %v184, %v123
  br i1 %v125, label %b27, label %b28
b26:
  call void @__flux_bounds_fail(i64 %v184, i64 %v116)
  unreachable
b27:
  %t5 = mul i64 %v184, 8
  %v126 = getelementptr i8, ptr %v121, i64 %t5
  %v127 = load double, ptr %v126
  %v128 = fadd double %v120, %v127
  %v129 = fadd double %v113, %v128
  store double %v129, ptr %v112
  br label %b21
b28:
  call void @__flux_bounds_fail(i64 %v184, i64 %v123)
  unreachable
b29:
  %v138 = getelementptr i8, ptr %v134, i64 0
  %v139 = load double, ptr %v138
  %v140 = fptosi double %v139 to i64
  call void @__flux_print_i64(i64 %v140)
  call void @__flux_print_newline()
  %v141 = load ptr, ptr %v24
  %v143 = load i64, ptr %v135
  %v146 = icmp ult i64 3999999, %v143
  br i1 %v146, label %b31, label %b32
b30:
  call void @__flux_bounds_fail(i64 0, i64 %v136)
  unreachable
b31:
  %v147 = getelementptr i8, ptr %v141, i64 31999992
  %v148 = load double, ptr %v147
  %v149 = fptosi double %v148 to i64
  call void @__flux_print_i64(i64 %v149)
  call void @__flux_print_newline()
  br label %b33
b32:
  call void @__flux_bounds_fail(i64 3999999, i64 %v143)
  unreachable
b33:
  %v152 = load ptr, ptr %v24
  call void @__flux_free(ptr %v152)
  store ptr null, ptr %v24
  store i64 0, ptr %v135
  %v154 = getelementptr i8, ptr %v24, i64 16
  store i64 0, ptr %v154
  br label %b34
b34:
  br label %b35
b35:
  br label %b36
b36:
  %v162 = load ptr, ptr %v16
  call void @__flux_free(ptr %v162)
  store ptr null, ptr %v16
  %v163 = getelementptr i8, ptr %v16, i64 8
  store i64 0, ptr %v163
  %v164 = getelementptr i8, ptr %v16, i64 16
  store i64 0, ptr %v164
  br label %b37
b37:
  br label %b38
b38:
  br label %b39
b39:
  %v172 = load ptr, ptr %v8
  call void @__flux_free(ptr %v172)
  store ptr null, ptr %v8
  %v173 = getelementptr i8, ptr %v8, i64 8
  store i64 0, ptr %v173
  %v174 = getelementptr i8, ptr %v8, i64 16
  store i64 0, ptr %v174
  br label %b40
b40:
  br label %b41
b41:
  ret i32 0
b42:
  %v185 = phi i64 [ 0, %b16 ], [ %v191, %b44 ]
  %v186 = icmp ult i64 %v185, 4000000
  br i1 %v186, label %b43, label %b22
b43:
  %v187 = load ptr, ptr %v24
  %v188 = getelementptr i8, ptr %v24, i64 8
  %v189 = load i64, ptr %v188
  br label %b45
b44:
  %v191 = add i64 %v185, 1
  br label %b42
b45:
  %t6 = mul i64 %v185, 8
  %v192 = getelementptr i8, ptr %v187, i64 %t6
  %v193 = load double, ptr %v192
  %v194 = load ptr, ptr %v8
  %v195 = getelementptr i8, ptr %v8, i64 8
  %v196 = load i64, ptr %v195
  br label %b46
b46:
  %t7 = mul i64 %v185, 8
  %v198 = getelementptr i8, ptr %v194, i64 %t7
  %v199 = load double, ptr %v198
  %v200 = load ptr, ptr %v16
  %v201 = getelementptr i8, ptr %v16, i64 8
  %v202 = load i64, ptr %v201
  br label %b47
b47:
  %t8 = mul i64 %v185, 8
  %v204 = getelementptr i8, ptr %v200, i64 %t8
  %v205 = load double, ptr %v204
  %v206 = fadd double %v199, %v205
  %v207 = fadd double %v193, %v206
  store double %v207, ptr %v192
  br label %b44
}


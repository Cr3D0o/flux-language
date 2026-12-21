; FLUX compiler native output (LLVM IR backend)
source_filename = "flux"
target triple = "arm64-apple-macosx14.0.0"

declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)
declare void @__flux_string_new(ptr nocapture) nounwind
declare void @__flux_string_push_str(ptr nocapture, ptr nocapture, i64) nounwind
declare void @__flux_print_newline() nounwind
declare void @__flux_print_u64(i64) nounwind
declare void @__flux_string_free(ptr nocapture) nounwind

@flux_str_0 = private unnamed_addr constant [9 x i8] c"abcdefgh\00", align 1

define i32 @main() {
b0:
  %v0 = alloca [16 x i8], align 8
  %v2 = alloca [16 x i8], align 8
  %v4 = alloca [24 x i8], align 8
  %v6 = alloca [24 x i8], align 8
  store ptr @flux_str_0, ptr %v0
  %v1 = getelementptr i8, ptr %v0, i64 8
  store i64 8, ptr %v1
  call void @llvm.memcpy.p0.p0.i64(ptr %v2, ptr %v0, i64 16, i1 false)
  call void @__flux_string_new(ptr %v4)
  call void @llvm.memcpy.p0.p0.i64(ptr %v6, ptr %v4, i64 24, i1 false)
  br label %b1
b1:
  %v25 = phi i64 [ 0, %b0 ], [ %v18, %b3 ]
  %v13 = icmp ult i64 %v25, 200000
  br i1 %v13, label %b2, label %b4
b2:
  %v14 = load ptr, ptr %v2
  %v15 = getelementptr i8, ptr %v2, i64 8
  %v16 = load i64, ptr %v15
  call void @__flux_string_push_str(ptr %v6, ptr %v14, i64 %v16)
  br label %b3
b3:
  %v18 = add i64 %v25, 1
  br label %b1
b4:
  %v19 = getelementptr i8, ptr %v6, i64 8
  %v20 = load i64, ptr %v19
  call void @__flux_print_u64(i64 %v20)
  call void @__flux_print_newline()
  br label %b5
b5:
  call void @__flux_string_free(ptr %v6)
  br label %b6
b6:
  br label %b7
b7:
  ret i32 0
}


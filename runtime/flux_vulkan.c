// FLUX Vulkan Compute backend.
//
// The Vulkan loader is opened dynamically, so a FLUX binary builds and runs on
// machines without a Vulkan runtime (gpu.available() returns false and GPU
// operations report a clear unavailable error). Kernels are SPIR-V 1.3 compute
// shaders with StorageBuffer descriptors: bindings 0..nbufs-1 hold slice
// buffers and binding nbufs holds the argument block (scalar slots followed by
// hidden slice lengths). Workgroup size is specialised per pipeline through
// LocalSizeId specialization constants, so a FLUX launch can choose its
// threadgroup size like Metal and CUDA.
//
// Device/queue/buffer/descriptor/pipeline/command-buffer/fence/query objects
// are managed here. Launches are recorded into one command buffer per batch,
// submitted with a fence, and exposed as asynchronous futures with GPU
// timestamps. Pipelines are cached in a VkPipelineCache (optionally persisted
// through FLUX_VULKAN_PIPELINE_CACHE).
#include "gpu_backend.h"

#include <dlfcn.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

// ---------------------------------------------------------------------------
// Minimal Vulkan 1.1 ABI declarations (no Vulkan SDK headers are required).
// ---------------------------------------------------------------------------

typedef uint32_t VkFlags;
typedef uint32_t VkBool32;
typedef uint64_t VkDeviceSize;
typedef int32_t VkResult;
typedef uint32_t VkStructureType;
typedef uint32_t VkPhysicalDeviceType;
typedef uint32_t VkQueueFlags;
typedef uint32_t VkMemoryPropertyFlags;
typedef uint32_t VkMemoryHeapFlags;
typedef uint32_t VkBufferUsageFlags;
typedef uint32_t VkBufferCreateFlags;
typedef uint32_t VkSharingMode;
typedef uint32_t VkDescriptorType;
typedef uint32_t VkShaderStageFlags;
typedef uint32_t VkDescriptorSetLayoutCreateFlags;
typedef uint32_t VkPipelineLayoutCreateFlags;
typedef uint32_t VkPipelineCreateFlags;
typedef uint32_t VkPipelineCacheCreateFlags;
typedef uint32_t VkCommandPoolCreateFlags;
typedef uint32_t VkCommandBufferLevel;
typedef uint32_t VkCommandBufferUsageFlags;
typedef uint32_t VkCommandBufferResetFlags;
typedef uint32_t VkFenceCreateFlags;
typedef uint32_t VkDescriptorPoolCreateFlags;
typedef uint32_t VkPipelineBindPoint;
typedef uint32_t VkPipelineStageFlags;
typedef uint32_t VkAccessFlags;
typedef uint32_t VkDependencyFlags;
typedef uint32_t VkQueryType;
typedef uint32_t VkQueryPipelineStatisticFlags;
typedef uint32_t VkQueryResultFlags;
typedef uint32_t VkMemoryMapFlags;
typedef uint32_t VkDeviceQueueCreateFlags;
typedef uint32_t VkDeviceCreateFlags;
typedef uint32_t VkInstanceCreateFlags;
typedef uint32_t VkPipelineShaderStageCreateFlags;
typedef uint32_t VkShaderStageFlagBits;

typedef struct VkInstance_T *VkInstance;
typedef struct VkPhysicalDevice_T *VkPhysicalDevice;
typedef struct VkDevice_T *VkDevice;
typedef struct VkQueue_T *VkQueue;
typedef struct VkCommandBuffer_T *VkCommandBuffer;
typedef uint64_t VkBuffer;
typedef uint64_t VkDeviceMemory;
typedef uint64_t VkShaderModule;
typedef uint64_t VkDescriptorSetLayout;
typedef uint64_t VkPipelineLayout;
typedef uint64_t VkPipeline;
typedef uint64_t VkPipelineCache;
typedef uint64_t VkCommandPool;
typedef uint64_t VkDescriptorPool;
typedef uint64_t VkDescriptorSet;
typedef uint64_t VkFence;
typedef uint64_t VkQueryPool;

#define VK_SUCCESS 0
#define VK_NOT_READY 1
#define VK_TRUE 1
#define VK_NULL_HANDLE 0
#define VK_QUEUE_COMPUTE_BIT 0x2u
#define VK_BUFFER_USAGE_TRANSFER_SRC_BIT 0x1u
#define VK_BUFFER_USAGE_TRANSFER_DST_BIT 0x2u
#define VK_BUFFER_USAGE_STORAGE_BUFFER_BIT 0x20u
#define VK_SHARING_MODE_EXCLUSIVE 0u
#define VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT 0x1u
#define VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT 0x2u
#define VK_MEMORY_PROPERTY_HOST_COHERENT_BIT 0x4u
#define VK_MEMORY_PROPERTY_HOST_CACHED_BIT 0x8u
#define VK_DESCRIPTOR_TYPE_STORAGE_BUFFER 7u
#define VK_SHADER_STAGE_COMPUTE_BIT 0x20u
#define VK_PIPELINE_BIND_POINT_COMPUTE 1u
#define VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT 0x2u
#define VK_COMMAND_BUFFER_LEVEL_PRIMARY 0u
#define VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT 0x1u
#define VK_FENCE_CREATE_SIGNALED_BIT 0x1u
#define VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT 0x1u
#define VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT 0x800u
#define VK_PIPELINE_STAGE_TRANSFER_BIT 0x1000u
#define VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT 0x2000u
#define VK_PIPELINE_STAGE_HOST_BIT 0x4000u
#define VK_ACCESS_SHADER_READ_BIT 0x20u
#define VK_ACCESS_SHADER_WRITE_BIT 0x40u
#define VK_ACCESS_TRANSFER_READ_BIT 0x800u
#define VK_ACCESS_TRANSFER_WRITE_BIT 0x1000u
#define VK_ACCESS_HOST_WRITE_BIT 0x4000u
#define VK_QUERY_TYPE_TIMESTAMP 2u
#define VK_QUERY_RESULT_64_BIT 0x1u
#define VK_QUERY_RESULT_WAIT_BIT 0x2u
#define VK_STRUCTURE_TYPE_APPLICATION_INFO 0u
#define VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO 1u
#define VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO 2u
#define VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO 3u
#define VK_STRUCTURE_TYPE_SUBMIT_INFO 4u
#define VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO 5u
#define VK_STRUCTURE_TYPE_FENCE_CREATE_INFO 8u
#define VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO 11u
#define VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO 12u
#define VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO 16u
#define VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO 17u
#define VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO 18u
#define VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO 29u
#define VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO 30u
#define VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO 32u
#define VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO 33u
#define VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO 34u
#define VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET 35u
#define VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO 39u
#define VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO 40u
#define VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO 42u
#define VK_STRUCTURE_TYPE_MEMORY_BARRIER 46u
#define VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2 1000059001u
#define VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES 1000094000u
#define VK_API_VERSION_1_1 0x00401000u
#define VK_WHOLE_SIZE (~(uint64_t)0)

typedef struct {
    uint32_t sType;
    const void *pNext;
    const char *pApplicationName;
    uint32_t applicationVersion;
    const char *pEngineName;
    uint32_t engineVersion;
    uint32_t apiVersion;
} VkApplicationInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkInstanceCreateFlags flags;
    const VkApplicationInfo *pApplicationInfo;
    uint32_t enabledLayerCount;
    const char *const *ppEnabledLayerNames;
    uint32_t enabledExtensionCount;
    const char *const *ppEnabledExtensionNames;
} VkInstanceCreateInfo;

typedef struct {
    uint32_t maxImageDimension1D;
    uint32_t maxImageDimension2D;
    uint32_t maxImageDimension3D;
    uint32_t maxImageDimensionCube;
    uint32_t maxImageArrayLayers;
    uint32_t maxTexelBufferElements;
    uint32_t maxUniformBufferRange;
    uint32_t maxStorageBufferRange;
    uint32_t maxPushConstantsSize;
    uint32_t maxMemoryAllocationCount;
    uint32_t maxSamplerAllocationCount;
    VkDeviceSize bufferImageGranularity;
    VkDeviceSize sparseAddressSpaceSize;
    uint32_t maxBoundDescriptorSets;
    uint32_t maxPerStageDescriptorSamplers;
    uint32_t maxPerStageDescriptorUniformBuffers;
    uint32_t maxPerStageDescriptorStorageBuffers;
    uint32_t maxPerStageDescriptorSampledImages;
    uint32_t maxPerStageDescriptorStorageImages;
    uint32_t maxPerStageDescriptorInputAttachments;
    uint32_t maxPerStageResources;
    uint32_t maxDescriptorSetSamplers;
    uint32_t maxDescriptorSetUniformBuffers;
    uint32_t maxDescriptorSetUniformBuffersDynamic;
    uint32_t maxDescriptorSetStorageBuffers;
    uint32_t maxDescriptorSetStorageBuffersDynamic;
    uint32_t maxDescriptorSetSampledImages;
    uint32_t maxDescriptorSetStorageImages;
    uint32_t maxDescriptorSetInputAttachments;
    uint32_t maxVertexInputAttributes;
    uint32_t maxVertexInputBindings;
    uint32_t maxVertexInputAttributeOffset;
    uint32_t maxVertexInputBindingStride;
    uint32_t maxVertexOutputComponents;
    uint32_t maxTessellationGenerationLevel;
    uint32_t maxTessellationPatchSize;
    uint32_t maxTessellationControlPerVertexInputComponents;
    uint32_t maxTessellationControlPerVertexOutputComponents;
    uint32_t maxTessellationControlPerPatchOutputComponents;
    uint32_t maxTessellationControlTotalOutputComponents;
    uint32_t maxTessellationEvaluationInputComponents;
    uint32_t maxTessellationEvaluationOutputComponents;
    uint32_t maxGeometryShaderInvocations;
    uint32_t maxGeometryInputComponents;
    uint32_t maxGeometryOutputComponents;
    uint32_t maxGeometryOutputVertices;
    uint32_t maxGeometryTotalOutputComponents;
    uint32_t maxFragmentInputComponents;
    uint32_t maxFragmentOutputAttachments;
    uint32_t maxFragmentDualSrcAttachments;
    uint32_t maxFragmentCombinedOutputResources;
    uint32_t maxComputeSharedMemorySize;
    uint32_t maxComputeWorkGroupCount[3];
    uint32_t maxComputeWorkGroupInvocations;
    uint32_t maxComputeWorkGroupSize[3];
    uint32_t subPixelPrecisionBits;
    uint32_t subTexelPrecisionBits;
    uint32_t mipmapPrecisionBits;
    uint32_t maxDrawIndexedIndexValue;
    uint32_t maxDrawIndirectCount;
    float maxSamplerLodBias;
    float maxSamplerAnisotropy;
    uint32_t maxViewports;
    uint32_t maxViewportDimensions[2];
    float viewportBoundsRange[2];
    uint32_t viewportSubPixelBits;
    size_t minMemoryMapAlignment;
    VkDeviceSize minTexelBufferOffsetAlignment;
    VkDeviceSize minUniformBufferOffsetAlignment;
    VkDeviceSize minStorageBufferOffsetAlignment;
    int32_t minTexelOffset;
    uint32_t maxTexelOffset;
    int32_t minTexelGatherOffset;
    uint32_t maxTexelGatherOffset;
    float minInterpolationOffset;
    float maxInterpolationOffset;
    uint32_t subPixelInterpolationOffsetBits;
    uint32_t maxFramebufferWidth;
    uint32_t maxFramebufferHeight;
    uint32_t maxFramebufferLayers;
    uint32_t framebufferColorSampleCounts;
    uint32_t framebufferDepthSampleCounts;
    uint32_t framebufferStencilSampleCounts;
    uint32_t framebufferNoAttachmentsSampleCounts;
    uint32_t maxColorAttachments;
    uint32_t sampledImageColorSampleCounts;
    uint32_t sampledImageIntegerSampleCounts;
    uint32_t sampledImageDepthSampleCounts;
    uint32_t sampledImageStencilSampleCounts;
    uint32_t storageImageSampleCounts;
    uint32_t maxSampleMaskWords;
    VkBool32 timestampComputeAndGraphics;
    float timestampPeriod;
    uint32_t maxClipDistances;
    uint32_t maxCullDistances;
    uint32_t maxCombinedClipAndCullDistances;
    uint32_t discreteQueuePriorities;
    float pointSizeRange[2];
    float lineWidthRange[2];
    float pointSizeGranularity;
    float lineWidthGranularity;
    VkBool32 strictLines;
    VkBool32 standardSampleLocations;
    VkDeviceSize optimalBufferCopyOffsetAlignment;
    VkDeviceSize optimalBufferCopyRowPitchAlignment;
    VkDeviceSize nonCoherentAtomSize;
} VkPhysicalDeviceLimits;

typedef struct {
    VkBool32 residencyStandard2DBlockShape;
    VkBool32 residencyStandard2DMultisampleBlockShape;
    VkBool32 residencyStandard3DBlockShape;
    VkBool32 residencyAlignedMipSize;
    VkBool32 residencyNonResidentStrict;
} VkPhysicalDeviceSparseProperties;

typedef struct {
    uint32_t apiVersion;
    uint32_t driverVersion;
    uint32_t vendorID;
    uint32_t deviceID;
    VkPhysicalDeviceType deviceType;
    char deviceName[256];
    uint8_t pipelineCacheUUID[16];
    VkPhysicalDeviceLimits limits;
    VkPhysicalDeviceSparseProperties sparseProperties;
} VkPhysicalDeviceProperties;

typedef struct {
    uint32_t sType;
    void *pNext;
    VkPhysicalDeviceProperties properties;
} VkPhysicalDeviceProperties2;

typedef struct {
    uint32_t sType;
    void *pNext;
    uint32_t subgroupSize;
    VkShaderStageFlags supportedStages;
    uint32_t supportedOperations;
    VkBool32 quadOperationsInAllStages;
} VkPhysicalDeviceSubgroupProperties;

typedef struct {
    VkBool32 robustBufferAccess;
    VkBool32 fullDrawIndexUint32;
    VkBool32 imageCubeArray;
    VkBool32 independentBlend;
    VkBool32 geometryShader;
    VkBool32 tessellationShader;
    VkBool32 sampleRateShading;
    VkBool32 dualSrcBlend;
    VkBool32 logicOp;
    VkBool32 multiDrawIndirect;
    VkBool32 drawIndirectFirstInstance;
    VkBool32 depthClamp;
    VkBool32 depthBiasClamp;
    VkBool32 fillModeNonSolid;
    VkBool32 depthBounds;
    VkBool32 wideLines;
    VkBool32 largePoints;
    VkBool32 alphaToOne;
    VkBool32 multiViewport;
    VkBool32 samplerAnisotropy;
    VkBool32 textureCompressionETC2;
    VkBool32 textureCompressionASTC_LDR;
    VkBool32 textureCompressionBC;
    VkBool32 occlusionQueryPrecise;
    VkBool32 pipelineStatisticsQuery;
    VkBool32 vertexPipelineStoresAndAtomics;
    VkBool32 fragmentStoresAndAtomics;
    VkBool32 shaderTessellationAndGeometryPointSize;
    VkBool32 shaderImageGatherExtended;
    VkBool32 shaderStorageImageExtendedFormats;
    VkBool32 shaderStorageImageMultisample;
    VkBool32 shaderStorageImageReadWithoutFormat;
    VkBool32 shaderStorageImageWriteWithoutFormat;
    VkBool32 shaderUniformBufferArrayDynamicIndexing;
    VkBool32 shaderSampledImageArrayDynamicIndexing;
    VkBool32 shaderStorageBufferArrayDynamicIndexing;
    VkBool32 shaderStorageImageArrayDynamicIndexing;
    VkBool32 shaderClipDistance;
    VkBool32 shaderCullDistance;
    VkBool32 shaderFloat64;
    VkBool32 shaderInt64;
    VkBool32 shaderInt16;
    VkBool32 shaderResourceResidency;
    VkBool32 shaderResourceMinLod;
    VkBool32 sparseBinding;
    VkBool32 sparseResidencyBuffer;
    VkBool32 sparseResidencyImage2D;
    VkBool32 sparseResidencyImage3D;
    VkBool32 sparseResidency2Samples;
    VkBool32 sparseResidency4Samples;
    VkBool32 sparseResidency8Samples;
    VkBool32 sparseResidency16Samples;
    VkBool32 sparseResidencyAliased;
    VkBool32 variableMultisampleRate;
    VkBool32 inheritedQueries;
} VkPhysicalDeviceFeatures;

typedef struct {
    uint32_t width, height, depth;
} VkExtent3D;

typedef struct {
    VkQueueFlags queueFlags;
    uint32_t queueCount;
    uint32_t timestampValidBits;
    VkExtent3D minImageTransferGranularity;
} VkQueueFamilyProperties;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkDeviceQueueCreateFlags flags;
    uint32_t queueFamilyIndex;
    uint32_t queueCount;
    const float *pQueuePriorities;
} VkDeviceQueueCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkDeviceCreateFlags flags;
    uint32_t queueCreateInfoCount;
    const VkDeviceQueueCreateInfo *pQueueCreateInfos;
    uint32_t enabledLayerCount;
    const char *const *ppEnabledLayerNames;
    uint32_t enabledExtensionCount;
    const char *const *ppEnabledExtensionNames;
    const VkPhysicalDeviceFeatures *pEnabledFeatures;
} VkDeviceCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkBufferCreateFlags flags;
    VkDeviceSize size;
    VkBufferUsageFlags usage;
    VkSharingMode sharingMode;
    uint32_t queueFamilyIndexCount;
    const uint32_t *pQueueFamilyIndices;
} VkBufferCreateInfo;

typedef struct {
    VkDeviceSize size;
    VkDeviceSize alignment;
    uint32_t memoryTypeBits;
} VkMemoryRequirements;

typedef struct {
    VkMemoryPropertyFlags propertyFlags;
    uint32_t heapIndex;
} VkMemoryType;

typedef struct {
    VkDeviceSize size;
    VkMemoryHeapFlags flags;
} VkMemoryHeap;

typedef struct {
    uint32_t memoryTypeCount;
    VkMemoryType memoryTypes[32];
    uint32_t memoryHeapCount;
    VkMemoryHeap memoryHeaps[16];
} VkPhysicalDeviceMemoryProperties;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkDeviceSize allocationSize;
    uint32_t memoryTypeIndex;
} VkMemoryAllocateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    uint32_t flags;
    size_t codeSize;
    const uint32_t *pCode;
} VkShaderModuleCreateInfo;

typedef struct {
    uint32_t binding;
    VkDescriptorType descriptorType;
    uint32_t descriptorCount;
    VkShaderStageFlags stageFlags;
    const void *pImmutableSamplers;
} VkDescriptorSetLayoutBinding;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkDescriptorSetLayoutCreateFlags flags;
    uint32_t bindingCount;
    const VkDescriptorSetLayoutBinding *pBindings;
} VkDescriptorSetLayoutCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkPipelineLayoutCreateFlags flags;
    uint32_t setLayoutCount;
    const VkDescriptorSetLayout *pSetLayouts;
    uint32_t pushConstantRangeCount;
    const void *pPushConstantRanges;
} VkPipelineLayoutCreateInfo;

typedef struct {
    uint32_t constantID;
    uint32_t offset;
    size_t size;
} VkSpecializationMapEntry;

typedef struct {
    uint32_t mapEntryCount;
    const VkSpecializationMapEntry *pMapEntries;
    size_t dataSize;
    const void *pData;
} VkSpecializationInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkPipelineShaderStageCreateFlags flags;
    VkShaderStageFlagBits stage;
    VkShaderModule module;
    const char *pName;
    const VkSpecializationInfo *pSpecializationInfo;
} VkPipelineShaderStageCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkPipelineCreateFlags flags;
    VkPipelineShaderStageCreateInfo stage;
    VkPipelineLayout layout;
    VkPipeline basePipelineHandle;
    int32_t basePipelineIndex;
} VkComputePipelineCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkPipelineCacheCreateFlags flags;
    size_t initialDataSize;
    const void *pInitialData;
} VkPipelineCacheCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkCommandPoolCreateFlags flags;
    uint32_t queueFamilyIndex;
} VkCommandPoolCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkCommandPool commandPool;
    VkCommandBufferLevel level;
    uint32_t commandBufferCount;
} VkCommandBufferAllocateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkCommandBufferUsageFlags flags;
    const void *pInheritanceInfo;
} VkCommandBufferBeginInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    uint32_t waitSemaphoreCount;
    const void *pWaitSemaphores;
    const VkPipelineStageFlags *pWaitDstStageMask;
    uint32_t commandBufferCount;
    const VkCommandBuffer *pCommandBuffers;
    uint32_t signalSemaphoreCount;
    const void *pSignalSemaphores;
} VkSubmitInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkFenceCreateFlags flags;
} VkFenceCreateInfo;

typedef struct {
    VkDescriptorType type;
    uint32_t descriptorCount;
} VkDescriptorPoolSize;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkDescriptorPoolCreateFlags flags;
    uint32_t maxSets;
    uint32_t poolSizeCount;
    const VkDescriptorPoolSize *pPoolSizes;
} VkDescriptorPoolCreateInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkDescriptorPool descriptorPool;
    uint32_t descriptorSetCount;
    const VkDescriptorSetLayout *pSetLayouts;
} VkDescriptorSetAllocateInfo;

typedef struct {
    VkBuffer buffer;
    VkDeviceSize offset;
    VkDeviceSize range;
} VkDescriptorBufferInfo;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkDescriptorSet dstSet;
    uint32_t dstBinding;
    uint32_t dstArrayElement;
    uint32_t descriptorCount;
    VkDescriptorType descriptorType;
    const void *pImageInfo;
    const VkDescriptorBufferInfo *pBufferInfo;
    const void *pTexelBufferView;
} VkWriteDescriptorSet;

typedef struct {
    VkDeviceSize srcOffset;
    VkDeviceSize dstOffset;
    VkDeviceSize size;
} VkBufferCopy;

typedef struct {
    uint32_t sType;
    const void *pNext;
    VkAccessFlags srcAccessMask;
    VkAccessFlags dstAccessMask;
} VkMemoryBarrier;

typedef struct {
    uint32_t sType;
    const void *pNext;
    uint32_t flags;
    VkQueryType queryType;
    uint32_t queryCount;
    VkQueryPipelineStatisticFlags pipelineStatistics;
} VkQueryPoolCreateInfo;

typedef struct {
    char extensionName[256];
    uint32_t specVersion;
} VkExtensionProperties;

typedef struct {
    VkResult (*vkCreateInstance)(const VkInstanceCreateInfo *, const void *, VkInstance *);
    void (*vkDestroyInstance)(VkInstance, const void *);
    VkResult (*vkEnumeratePhysicalDevices)(VkInstance, uint32_t *, VkPhysicalDevice *);
    void (*vkGetPhysicalDeviceProperties)(VkPhysicalDevice, VkPhysicalDeviceProperties *);
    void (*vkGetPhysicalDeviceFeatures)(VkPhysicalDevice, VkPhysicalDeviceFeatures *);
    void (*vkGetPhysicalDeviceQueueFamilyProperties)(VkPhysicalDevice, uint32_t *, VkQueueFamilyProperties *);
    void (*vkGetPhysicalDeviceMemoryProperties)(VkPhysicalDevice, VkPhysicalDeviceMemoryProperties *);
    void (*vkGetPhysicalDeviceProperties2)(VkPhysicalDevice, VkPhysicalDeviceProperties2 *);
    VkResult (*vkEnumerateDeviceExtensionProperties)(VkPhysicalDevice, const char *, uint32_t *, VkExtensionProperties *);
    VkResult (*vkCreateDevice)(VkPhysicalDevice, const VkDeviceCreateInfo *, const void *, VkDevice *);
    void (*vkDestroyDevice)(VkDevice, const void *);
    void (*vkGetDeviceQueue)(VkDevice, uint32_t, uint32_t, VkQueue *);
    VkResult (*vkDeviceWaitIdle)(VkDevice);
    VkResult (*vkCreateBuffer)(VkDevice, const VkBufferCreateInfo *, const void *, VkBuffer *);
    void (*vkDestroyBuffer)(VkDevice, VkBuffer, const void *);
    void (*vkGetBufferMemoryRequirements)(VkDevice, VkBuffer, VkMemoryRequirements *);
    VkResult (*vkAllocateMemory)(VkDevice, const VkMemoryAllocateInfo *, const void *, VkDeviceMemory *);
    void (*vkFreeMemory)(VkDevice, VkDeviceMemory, const void *);
    VkResult (*vkBindBufferMemory)(VkDevice, VkBuffer, VkDeviceMemory, VkDeviceSize);
    VkResult (*vkMapMemory)(VkDevice, VkDeviceMemory, VkDeviceSize, VkDeviceSize, VkMemoryMapFlags, void **);
    void (*vkUnmapMemory)(VkDevice, VkDeviceMemory);
    VkResult (*vkCreateShaderModule)(VkDevice, const VkShaderModuleCreateInfo *, const void *, VkShaderModule *);
    void (*vkDestroyShaderModule)(VkDevice, VkShaderModule, const void *);
    VkResult (*vkCreateDescriptorSetLayout)(VkDevice, const VkDescriptorSetLayoutCreateInfo *, const void *, VkDescriptorSetLayout *);
    void (*vkDestroyDescriptorSetLayout)(VkDevice, VkDescriptorSetLayout, const void *);
    VkResult (*vkCreatePipelineLayout)(VkDevice, const VkPipelineLayoutCreateInfo *, const void *, VkPipelineLayout *);
    void (*vkDestroyPipelineLayout)(VkDevice, VkPipelineLayout, const void *);
    VkResult (*vkCreateComputePipelines)(VkDevice, VkPipelineCache, uint32_t, const VkComputePipelineCreateInfo *, const void *, VkPipeline *);
    void (*vkDestroyPipeline)(VkDevice, VkPipeline, const void *);
    VkResult (*vkCreatePipelineCache)(VkDevice, const VkPipelineCacheCreateInfo *, const void *, VkPipelineCache *);
    void (*vkDestroyPipelineCache)(VkDevice, VkPipelineCache, const void *);
    VkResult (*vkGetPipelineCacheData)(VkDevice, VkPipelineCache, size_t *, void *);
    VkResult (*vkCreateCommandPool)(VkDevice, const VkCommandPoolCreateInfo *, const void *, VkCommandPool *);
    void (*vkDestroyCommandPool)(VkDevice, VkCommandPool, const void *);
    VkResult (*vkAllocateCommandBuffers)(VkDevice, const VkCommandBufferAllocateInfo *, VkCommandBuffer *);
    void (*vkFreeCommandBuffers)(VkDevice, VkCommandPool, uint32_t, const VkCommandBuffer *);
    VkResult (*vkResetCommandBuffer)(VkCommandBuffer, VkCommandBufferResetFlags);
    VkResult (*vkBeginCommandBuffer)(VkCommandBuffer, const VkCommandBufferBeginInfo *);
    VkResult (*vkEndCommandBuffer)(VkCommandBuffer);
    void (*vkCmdBindPipeline)(VkCommandBuffer, VkPipelineBindPoint, VkPipeline);
    void (*vkCmdBindDescriptorSets)(VkCommandBuffer, VkPipelineBindPoint, VkPipelineLayout, uint32_t, uint32_t, const VkDescriptorSet *, uint32_t, const uint32_t *);
    void (*vkCmdDispatch)(VkCommandBuffer, uint32_t, uint32_t, uint32_t);
    void (*vkCmdCopyBuffer)(VkCommandBuffer, VkBuffer, VkBuffer, uint32_t, const VkBufferCopy *);
    void (*vkCmdFillBuffer)(VkCommandBuffer, VkBuffer, VkDeviceSize, VkDeviceSize, uint32_t);
    void (*vkCmdPipelineBarrier)(VkCommandBuffer, VkPipelineStageFlags, VkPipelineStageFlags, VkDependencyFlags, uint32_t, const VkMemoryBarrier *, uint32_t, const void *, uint32_t, const void *);
    void (*vkCmdResetQueryPool)(VkCommandBuffer, VkQueryPool, uint32_t, uint32_t);
    void (*vkCmdWriteTimestamp)(VkCommandBuffer, VkPipelineStageFlags, VkQueryPool, uint32_t);
    VkResult (*vkCreateQueryPool)(VkDevice, const VkQueryPoolCreateInfo *, const void *, VkQueryPool *);
    void (*vkDestroyQueryPool)(VkDevice, VkQueryPool, const void *);
    VkResult (*vkGetQueryPoolResults)(VkDevice, VkQueryPool, uint32_t, uint32_t, size_t, void *, VkDeviceSize, VkQueryResultFlags);
    VkResult (*vkCreateDescriptorPool)(VkDevice, const VkDescriptorPoolCreateInfo *, const void *, VkDescriptorPool *);
    void (*vkDestroyDescriptorPool)(VkDevice, VkDescriptorPool, const void *);
    VkResult (*vkAllocateDescriptorSets)(VkDevice, const VkDescriptorSetAllocateInfo *, VkDescriptorSet *);
    void (*vkUpdateDescriptorSets)(VkDevice, uint32_t, const VkWriteDescriptorSet *, uint32_t, const void *);
    VkResult (*vkCreateFence)(VkDevice, const VkFenceCreateInfo *, const void *, VkFence *);
    void (*vkDestroyFence)(VkDevice, VkFence, const void *);
    VkResult (*vkWaitForFences)(VkDevice, uint32_t, const VkFence *, VkBool32, uint64_t);
    VkResult (*vkResetFences)(VkDevice, uint32_t, const VkFence *);
    VkResult (*vkGetFenceStatus)(VkDevice, VkFence);
    VkResult (*vkQueueSubmit)(VkQueue, uint32_t, const VkSubmitInfo *, VkFence);
} VulkanApi;

// ---------------------------------------------------------------------------
// Runtime state
// ---------------------------------------------------------------------------

#define VULKAN_MAX_DEVICES 16
#define VULKAN_MAX_ARGS 64
#define VULKAN_MAX_BINDINGS 64
#define VULKAN_MAX_SLOTS 1048576u
#define VULKAN_MAX_FUTURES 256
#define VULKAN_SETS_PER_POOL 64
#define VULKAN_MAX_KERNELS 4096

typedef struct {
    VkBuffer buffer;
    VkDeviceMemory mem;
    void *map;
    VkDeviceSize alloc_size;
    uint64_t count;
    uint64_t bytes;
    VkMemoryPropertyFlags props;
    uint32_t gen;
    int live;
} VulkanBuf;

typedef struct {
    uint32_t kernel;
    uint32_t group_x;
    VkPipeline pipeline;
} CachedPipeline;

typedef struct {
    VkDescriptorPool pool;
    uint32_t used;
} DescPoolChunk;

typedef struct {
    VkBuffer buffer;
    VkDeviceMemory mem;
    uint8_t *map;
    VkDeviceSize capacity;
    VkDeviceSize used;
} ArgsChunk;

typedef struct VulkanBatch {
    VkCommandBuffer cmd;
    VkFence fence;
    VkQueryPool query;
    int has_query;
    int ts_enabled;
    int launch_count;
    uint64_t cpu_start_ns;
    uint64_t cpu_elapsed_ns;
    DescPoolChunk *dpools;
    int ndpools;
    int cap_dpools;
    ArgsChunk *chunks;
    int nchunks;
    int cap_chunks;
} VulkanBatch;

typedef struct {
    uint32_t gen;
    int used;
    int finished;
    int failed;
    int reusable;
    uint64_t gpu_ns;
    VulkanBatch *batch;
} VulkanFuture;

typedef struct {
    uint32_t entry_fn;
    int has_spec;
    uint32_t spec_id[3];
    int has_fixed;
    uint32_t fixed[3];
    int has_spec_raw;
    uint32_t raw_spec[3];
} KernelMeta;

typedef struct {
    uint32_t target;
    uint32_t spec_no;
} SpecDecoration;

static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
static VulkanApi g_vk;
static void *g_lib = NULL;

static int g_probe_tried = 0;
static int g_probe_ok = 0;
static char g_probe_err[512];
static VkInstance g_instance = NULL;
static VkPhysicalDevice g_phys[VULKAN_MAX_DEVICES];
static VkPhysicalDeviceProperties g_props[VULKAN_MAX_DEVICES];
static VkPhysicalDeviceFeatures g_feats[VULKAN_MAX_DEVICES];
static VkPhysicalDeviceMemoryProperties g_memprops[VULKAN_MAX_DEVICES];
static uint32_t g_compute_family[VULKAN_MAX_DEVICES];
static uint32_t g_timestamp_bits[VULKAN_MAX_DEVICES];
static uint32_t g_subgroup_size[VULKAN_MAX_DEVICES];
static uint32_t g_subgroup_ops[VULKAN_MAX_DEVICES];
static VkShaderStageFlags g_subgroup_stages[VULKAN_MAX_DEVICES];
static int g_subgroup_props_known[VULKAN_MAX_DEVICES];
static int64_t g_device_count = 0;
static int64_t g_selected = 0;

static int g_context_ready = 0;
static VkDevice g_device = NULL;
static VkQueue g_queue = NULL;
static uint32_t g_queue_family = 0;
static uint32_t g_max_threads = 1024;
static uint32_t g_max_group_x = 1024;
static uint32_t g_max_grid_x = 65535;
static uint32_t g_binding_count = 8;
static uint64_t g_min_ssbo_align = 16;
static uint32_t g_subgroup = 32;
static float g_timestamp_period_ns = 1.0f;
static int g_timestamps_ok = 0;
static VkPhysicalDeviceMemoryProperties g_mem = {0};
static VkDescriptorSetLayout g_desc_layout = 0;
static VkPipelineLayout g_pipeline_layout = 0;
static VkPipelineCache g_pipeline_cache = 0;
static VkCommandPool g_cmd_pool = 0;
static VkCommandPool g_scratch_pool = 0;
static VkCommandBuffer g_scratch_cmd = NULL;
static VkFence g_scratch_fence = 0;

static int g_ready = 0;
static VkShaderModule g_shader_module = 0;
static uint32_t *g_spirv_words = NULL;
static size_t g_spirv_word_count = 0;
static KernelMeta *g_kernel_meta = NULL;
static int g_kernel_count = 0;
static CachedPipeline *g_pipes = NULL;
static int g_pipe_count = 0;
static int g_pipe_cap = 0;

static VulkanBuf *g_bufs = NULL;
static size_t g_buf_count = 0;
static size_t g_buf_cap = 0;
static uint32_t *g_free_slots = NULL;
static size_t g_free_len = 0;
static size_t g_free_cap = 0;

static VulkanBatch *g_batch = NULL;
static VulkanFuture g_futures[VULKAN_MAX_FUTURES];
static uint64_t g_last_gpu_ns = 0;

static int gpu_disabled_env(void) {
    const char *env = getenv("FLUX_DISABLE_GPU");
    return env && env[0] && atoi(env) != 0;
}

static void vulkan_fail(const char *fmt, ...) {
    char msg[2048];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(msg, sizeof(msg), fmt, ap);
    va_end(ap);
    fprintf(stderr, "FLUX GPU error: %s\n", msg);
    fflush(NULL);
    _exit(1);
}

static uint64_t now_ns(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) == 0) {
        return (uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec;
    }
    return 0;
}

static int load_sym(void *lib, const char *name, void *dst, size_t size) {
    void *p = dlsym(lib, name);
    if (!p) return 0;
    memcpy(dst, &p, size < sizeof(p) ? size : sizeof(p));
    return 1;
}

#define LOAD_REQ(field, sym) \
    do { if (!load_sym(g_lib, (sym), &(g_vk.field), sizeof(g_vk.field))) { \
        snprintf(g_probe_err, sizeof(g_probe_err), "Vulkan loader symbol %s is missing", (sym)); \
        return 0; } } while (0)
#define LOAD_OPT(field, sym) \
    do { (void)load_sym(g_lib, (sym), &(g_vk.field), sizeof(g_vk.field)); } while (0)

static void *open_loader(void) {
    const char *env = getenv("FLUX_VULKAN_LIB");
    if (env && env[0]) return dlopen(env, RTLD_NOW | RTLD_LOCAL);
#ifdef __APPLE__
    static const char *names[] = {
        "libvulkan.dylib", "libvulkan.1.dylib",
        "/opt/homebrew/lib/libvulkan.dylib", "/opt/homebrew/lib/libvulkan.1.dylib",
        "/usr/local/lib/libvulkan.dylib", NULL
    };
#else
    static const char *names[] = {
        "libvulkan.so.1", "libvulkan.so",
        "/usr/lib/x86_64-linux-gnu/libvulkan.so.1", "/usr/lib/aarch64-linux-gnu/libvulkan.so.1",
        "/usr/local/lib/libvulkan.so.1", NULL
    };
#endif
    for (int i = 0; names[i]; i++) {
        void *h = dlopen(names[i], RTLD_NOW | RTLD_LOCAL);
        if (h) return h;
    }
    return NULL;
}

static int load_loader_symbols(void) {
    LOAD_REQ(vkCreateInstance, "vkCreateInstance");
    LOAD_REQ(vkDestroyInstance, "vkDestroyInstance");
    LOAD_REQ(vkEnumeratePhysicalDevices, "vkEnumeratePhysicalDevices");
    LOAD_REQ(vkGetPhysicalDeviceProperties, "vkGetPhysicalDeviceProperties");
    LOAD_REQ(vkGetPhysicalDeviceFeatures, "vkGetPhysicalDeviceFeatures");
    LOAD_REQ(vkGetPhysicalDeviceQueueFamilyProperties, "vkGetPhysicalDeviceQueueFamilyProperties");
    LOAD_REQ(vkGetPhysicalDeviceMemoryProperties, "vkGetPhysicalDeviceMemoryProperties");
    LOAD_REQ(vkCreateDevice, "vkCreateDevice");
    LOAD_REQ(vkDestroyDevice, "vkDestroyDevice");
    LOAD_REQ(vkGetDeviceQueue, "vkGetDeviceQueue");
    LOAD_REQ(vkDeviceWaitIdle, "vkDeviceWaitIdle");
    LOAD_REQ(vkCreateBuffer, "vkCreateBuffer");
    LOAD_REQ(vkDestroyBuffer, "vkDestroyBuffer");
    LOAD_REQ(vkGetBufferMemoryRequirements, "vkGetBufferMemoryRequirements");
    LOAD_REQ(vkAllocateMemory, "vkAllocateMemory");
    LOAD_REQ(vkFreeMemory, "vkFreeMemory");
    LOAD_REQ(vkBindBufferMemory, "vkBindBufferMemory");
    LOAD_REQ(vkMapMemory, "vkMapMemory");
    LOAD_REQ(vkUnmapMemory, "vkUnmapMemory");
    LOAD_REQ(vkCreateShaderModule, "vkCreateShaderModule");
    LOAD_REQ(vkDestroyShaderModule, "vkDestroyShaderModule");
    LOAD_REQ(vkCreateDescriptorSetLayout, "vkCreateDescriptorSetLayout");
    LOAD_REQ(vkDestroyDescriptorSetLayout, "vkDestroyDescriptorSetLayout");
    LOAD_REQ(vkCreatePipelineLayout, "vkCreatePipelineLayout");
    LOAD_REQ(vkDestroyPipelineLayout, "vkDestroyPipelineLayout");
    LOAD_REQ(vkCreateComputePipelines, "vkCreateComputePipelines");
    LOAD_REQ(vkDestroyPipeline, "vkDestroyPipeline");
    LOAD_REQ(vkCreateCommandPool, "vkCreateCommandPool");
    LOAD_REQ(vkDestroyCommandPool, "vkDestroyCommandPool");
    LOAD_REQ(vkAllocateCommandBuffers, "vkAllocateCommandBuffers");
    LOAD_REQ(vkFreeCommandBuffers, "vkFreeCommandBuffers");
    LOAD_REQ(vkResetCommandBuffer, "vkResetCommandBuffer");
    LOAD_REQ(vkBeginCommandBuffer, "vkBeginCommandBuffer");
    LOAD_REQ(vkEndCommandBuffer, "vkEndCommandBuffer");
    LOAD_REQ(vkCmdBindPipeline, "vkCmdBindPipeline");
    LOAD_REQ(vkCmdBindDescriptorSets, "vkCmdBindDescriptorSets");
    LOAD_REQ(vkCmdDispatch, "vkCmdDispatch");
    LOAD_REQ(vkCmdCopyBuffer, "vkCmdCopyBuffer");
    LOAD_REQ(vkCmdFillBuffer, "vkCmdFillBuffer");
    LOAD_REQ(vkCmdPipelineBarrier, "vkCmdPipelineBarrier");
    LOAD_REQ(vkCreateDescriptorPool, "vkCreateDescriptorPool");
    LOAD_REQ(vkDestroyDescriptorPool, "vkDestroyDescriptorPool");
    LOAD_REQ(vkAllocateDescriptorSets, "vkAllocateDescriptorSets");
    LOAD_REQ(vkUpdateDescriptorSets, "vkUpdateDescriptorSets");
    LOAD_REQ(vkCreateFence, "vkCreateFence");
    LOAD_REQ(vkDestroyFence, "vkDestroyFence");
    LOAD_REQ(vkWaitForFences, "vkWaitForFences");
    LOAD_REQ(vkResetFences, "vkResetFences");
    LOAD_REQ(vkGetFenceStatus, "vkGetFenceStatus");
    LOAD_REQ(vkQueueSubmit, "vkQueueSubmit");
    LOAD_OPT(vkGetPhysicalDeviceProperties2, "vkGetPhysicalDeviceProperties2");
    LOAD_OPT(vkEnumerateDeviceExtensionProperties, "vkEnumerateDeviceExtensionProperties");
    LOAD_OPT(vkCreatePipelineCache, "vkCreatePipelineCache");
    LOAD_OPT(vkDestroyPipelineCache, "vkDestroyPipelineCache");
    LOAD_OPT(vkGetPipelineCacheData, "vkGetPipelineCacheData");
    LOAD_OPT(vkCmdResetQueryPool, "vkCmdResetQueryPool");
    LOAD_OPT(vkCmdWriteTimestamp, "vkCmdWriteTimestamp");
    LOAD_OPT(vkCreateQueryPool, "vkCreateQueryPool");
    LOAD_OPT(vkDestroyQueryPool, "vkDestroyQueryPool");
    LOAD_OPT(vkGetQueryPoolResults, "vkGetQueryPoolResults");
    return 1;
}

// ---------------------------------------------------------------------------
// Device discovery and capability probing
// ---------------------------------------------------------------------------

static int find_memory_type(const VkPhysicalDeviceMemoryProperties *mp, uint32_t type_bits,
                            VkMemoryPropertyFlags required, VkMemoryPropertyFlags preferred) {
    int best = -1;
    int best_score = -1;
    for (uint32_t i = 0; i < mp->memoryTypeCount; i++) {
        if (!(type_bits & (1u << i))) continue;
        VkMemoryPropertyFlags props = mp->memoryTypes[i].propertyFlags;
        if ((props & required) != required) continue;
        int score = 0;
        for (uint32_t bit = 1; bit != 0 && bit <= 0x80000000u; bit <<= 1) {
            if ((preferred & bit) && (props & bit)) score++;
        }
        if (score > best_score) { best = (int)i; best_score = score; }
    }
    return best;
}

static uint32_t cap_major(uint32_t v) { return (v >> 22) & 0x7Fu; }
static uint32_t cap_minor(uint32_t v) { return (v >> 12) & 0x3FFu; }

static int ensure_probe_locked(void) {
    if (gpu_disabled_env()) {
        snprintf(g_probe_err, sizeof(g_probe_err), "FLUX_DISABLE_GPU is set");
        return 0;
    }
    if (g_probe_tried) return g_probe_ok;
    g_probe_tried = 1;
    g_lib = open_loader();
    if (!g_lib) {
        snprintf(g_probe_err, sizeof(g_probe_err), "Vulkan loader library not found (install a Vulkan runtime or MoltenVK)");
        return 0;
    }
    if (!load_loader_symbols()) return 0;
    VkApplicationInfo app;
    memset(&app, 0, sizeof(app));
    app.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO;
    app.pApplicationName = "FLUX";
    app.applicationVersion = 1;
    app.pEngineName = "FLUX";
    app.engineVersion = 1;
    app.apiVersion = VK_API_VERSION_1_1;
    VkInstanceCreateInfo ici;
    memset(&ici, 0, sizeof(ici));
    ici.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO;
    ici.pApplicationInfo = &app;
    VkResult r = g_vk.vkCreateInstance(&ici, NULL, &g_instance);
    if ((r != VK_SUCCESS || !g_instance) && r == -9) {
        // Portability drivers (for example MoltenVK) are only enumerated when
        // the application opts in with VK_KHR_portability_enumeration.
        const char *port_ext[] = { "VK_KHR_portability_enumeration" };
        ici.flags = 0x00000001u; // VK_INSTANCE_CREATE_ENUMERATE_PORTABILITY_BIT_KHR
        ici.enabledExtensionCount = 1;
        ici.ppEnabledExtensionNames = port_ext;
        g_instance = NULL;
        r = g_vk.vkCreateInstance(&ici, NULL, &g_instance);
    }
    if (r != VK_SUCCESS || !g_instance) {
        g_instance = NULL;
        snprintf(g_probe_err, sizeof(g_probe_err), "Vulkan instance creation failed (code %d)", r);
        return 0;
    }
    uint32_t n = 0;
    r = g_vk.vkEnumeratePhysicalDevices(g_instance, &n, NULL);
    if (r != VK_SUCCESS || n == 0) {
        snprintf(g_probe_err, sizeof(g_probe_err), n == 0 ? "no Vulkan physical devices found" : "Vulkan physical device enumeration failed (code %d)", r);
        return 0;
    }
    if (n > 64) n = 64;
    VkPhysicalDevice *all = (VkPhysicalDevice *)calloc(n, sizeof(VkPhysicalDevice));
    if (!all) {
        snprintf(g_probe_err, sizeof(g_probe_err), "out of host memory for Vulkan device enumeration");
        return 0;
    }
    uint32_t got = n;
    r = g_vk.vkEnumeratePhysicalDevices(g_instance, &got, all);
    if (r != VK_SUCCESS && r != 5 /* VK_INCOMPLETE */) {
        snprintf(g_probe_err, sizeof(g_probe_err), "Vulkan physical device enumeration failed (code %d)", r);
        free(all);
        return 0;
    }
    int count = 0;
    for (uint32_t i = 0; i < got && count < VULKAN_MAX_DEVICES; i++) {
        VkPhysicalDeviceProperties props;
        VkPhysicalDeviceFeatures feats;
        VkPhysicalDeviceMemoryProperties memp;
        memset(&props, 0, sizeof(props));
        memset(&feats, 0, sizeof(feats));
        memset(&memp, 0, sizeof(memp));
        g_vk.vkGetPhysicalDeviceProperties(all[i], &props);
        g_vk.vkGetPhysicalDeviceFeatures(all[i], &feats);
        g_vk.vkGetPhysicalDeviceMemoryProperties(all[i], &memp);
        uint32_t qf_count = 0;
        g_vk.vkGetPhysicalDeviceQueueFamilyProperties(all[i], &qf_count, NULL);
        if (qf_count == 0 || qf_count > 256) continue;
        VkQueueFamilyProperties *qf = (VkQueueFamilyProperties *)calloc(qf_count, sizeof(VkQueueFamilyProperties));
        if (!qf) continue;
        g_vk.vkGetPhysicalDeviceQueueFamilyProperties(all[i], &qf_count, qf);
        int fam = -1;
        uint32_t ts_bits = 0;
        for (uint32_t q = 0; q < qf_count; q++) {
            if ((qf[q].queueFlags & VK_QUEUE_COMPUTE_BIT) && qf[q].queueCount > 0) {
                fam = (int)q;
                ts_bits = qf[q].timestampValidBits;
                if (ts_bits > 0) break;
            }
        }
        free(qf);
        if (fam < 0) continue;
        uint32_t subgroup = 32;
        uint32_t subgroup_ops = 0;
        VkShaderStageFlags subgroup_stages = 0;
        int subgroup_known = 0;
        if (g_vk.vkGetPhysicalDeviceProperties2) {
            VkPhysicalDeviceSubgroupProperties sp;
            memset(&sp, 0, sizeof(sp));
            sp.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES;
            VkPhysicalDeviceProperties2 p2;
            memset(&p2, 0, sizeof(p2));
            p2.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
            p2.pNext = &sp;
            g_vk.vkGetPhysicalDeviceProperties2(all[i], &p2);
            if (sp.subgroupSize > 0) subgroup = sp.subgroupSize;
            subgroup_ops = sp.supportedOperations;
            subgroup_stages = sp.supportedStages;
            subgroup_known = 1;
        }
        g_phys[count] = all[i];
        g_props[count] = props;
        g_feats[count] = feats;
        g_memprops[count] = memp;
        g_compute_family[count] = (uint32_t)fam;
        g_timestamp_bits[count] = ts_bits;
        g_subgroup_size[count] = subgroup;
        g_subgroup_ops[count] = subgroup_ops;
        g_subgroup_stages[count] = subgroup_stages;
        g_subgroup_props_known[count] = subgroup_known;
        count++;
    }
    free(all);
    g_device_count = count;
    if (count <= 0) {
        snprintf(g_probe_err, sizeof(g_probe_err), "no Vulkan device with a compute queue was found");
        return 0;
    }
    g_selected = 0;
    g_probe_ok = 1;
    return 1;
}

static int memory_props_has_unified(const VkPhysicalDeviceMemoryProperties *mp) {
    for (uint32_t i = 0; i < mp->memoryTypeCount; i++) {
        VkMemoryPropertyFlags props = mp->memoryTypes[i].propertyFlags;
        if ((props & (VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT | VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT)) ==
            (VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT | VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT)) return 1;
    }
    return 0;
}

static uint64_t memory_props_total(const VkPhysicalDeviceMemoryProperties *mp) {
    uint64_t local = 0, all = 0;
    for (uint32_t i = 0; i < mp->memoryHeapCount; i++) {
        all += (uint64_t)mp->memoryHeaps[i].size;
        if (mp->memoryHeaps[i].flags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT) {
            local += (uint64_t)mp->memoryHeaps[i].size;
        }
    }
    return local > 0 ? local : all;
}

static uint32_t max_group_x_for_props(const VkPhysicalDeviceProperties *props) {
    uint32_t lim = props->limits.maxComputeWorkGroupInvocations;
    uint32_t x = props->limits.maxComputeWorkGroupSize[0];
    if (lim == 0 || (x > 0 && x < lim)) lim = x;
    if (lim == 0) lim = 1;
    return lim;
}

// ---------------------------------------------------------------------------
// Context, pipelines and cache
// ---------------------------------------------------------------------------

static void destroy_buffer_obj_locked(VkBuffer buf, VkDeviceMemory mem, void *map) {
    if (!g_device) return;
    if (map && mem) g_vk.vkUnmapMemory(g_device, mem);
    if (buf) g_vk.vkDestroyBuffer(g_device, buf, NULL);
    if (mem) g_vk.vkFreeMemory(g_device, mem, NULL);
}

static int create_buffer_obj_locked(VkDeviceSize size, VkBufferUsageFlags usage, int host_required,
                                    VkBuffer *out_buf, VkDeviceMemory *out_mem, void **out_map,
                                    VkMemoryPropertyFlags *out_props, VkDeviceSize *out_alloc,
                                    VkDeviceSize *out_offset) {
    if (size == 0) size = 1;
    VkBufferCreateInfo bci;
    memset(&bci, 0, sizeof(bci));
    bci.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO;
    bci.size = size;
    bci.usage = usage;
    bci.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
    VkBuffer buf = 0;
    VkResult r = g_vk.vkCreateBuffer(g_device, &bci, NULL, &buf);
    if (r != VK_SUCCESS) return r ? r : -1;
    VkMemoryRequirements req;
    memset(&req, 0, sizeof(req));
    g_vk.vkGetBufferMemoryRequirements(g_device, buf, &req);
    int mt = -1;
    if (host_required) {
        mt = find_memory_type(&g_mem, req.memoryTypeBits,
                              VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
                              VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT | VK_MEMORY_PROPERTY_HOST_CACHED_BIT);
    } else {
        mt = find_memory_type(&g_mem, req.memoryTypeBits, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT,
                              VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT);
        if (mt < 0) {
            mt = find_memory_type(&g_mem, req.memoryTypeBits, 0,
                                  VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT);
        }
        if (mt < 0) mt = find_memory_type(&g_mem, req.memoryTypeBits, 0, 0);
    }
    if (mt < 0) {
        g_vk.vkDestroyBuffer(g_device, buf, NULL);
        return -100;
    }
    VkMemoryAllocateInfo mai;
    memset(&mai, 0, sizeof(mai));
    mai.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO;
    mai.allocationSize = req.size;
    mai.memoryTypeIndex = (uint32_t)mt;
    VkDeviceMemory mem = 0;
    r = g_vk.vkAllocateMemory(g_device, &mai, NULL, &mem);
    if (r != VK_SUCCESS) {
        g_vk.vkDestroyBuffer(g_device, buf, NULL);
        return r;
    }
    r = g_vk.vkBindBufferMemory(g_device, buf, mem, 0);
    if (r != VK_SUCCESS) {
        g_vk.vkDestroyBuffer(g_device, buf, NULL);
        g_vk.vkFreeMemory(g_device, mem, NULL);
        return r;
    }
    VkMemoryPropertyFlags props = g_mem.memoryTypes[mt].propertyFlags;
    void *map = NULL;
    if (props & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT) {
        r = g_vk.vkMapMemory(g_device, mem, 0, VK_WHOLE_SIZE, 0, &map);
        if (r != VK_SUCCESS) map = NULL;
    }
    *out_buf = buf;
    *out_mem = mem;
    *out_map = map;
    if (out_props) *out_props = props;
    if (out_alloc) *out_alloc = req.size;
    if (out_offset) *out_offset = req.alignment;
    return VK_SUCCESS;
}

static void scratch_begin_locked(void) {
    VkResult r = g_vk.vkResetCommandBuffer(g_scratch_cmd, 0);
    if (r != VK_SUCCESS) vulkan_fail("Vulkan scratch command buffer reset failed (code %d)", r);
    VkCommandBufferBeginInfo bi;
    memset(&bi, 0, sizeof(bi));
    bi.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO;
    bi.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
    r = g_vk.vkBeginCommandBuffer(g_scratch_cmd, &bi);
    if (r != VK_SUCCESS) vulkan_fail("Vulkan scratch command buffer begin failed (code %d)", r);
}

static void scratch_submit_wait_locked(void) {
    VkResult r = g_vk.vkEndCommandBuffer(g_scratch_cmd);
    if (r != VK_SUCCESS) vulkan_fail("Vulkan scratch command buffer end failed (code %d)", r);
    r = g_vk.vkResetFences(g_device, 1, &g_scratch_fence);
    if (r != VK_SUCCESS) vulkan_fail("Vulkan scratch fence reset failed (code %d)", r);
    VkSubmitInfo si;
    memset(&si, 0, sizeof(si));
    si.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO;
    si.commandBufferCount = 1;
    si.pCommandBuffers = &g_scratch_cmd;
    r = g_vk.vkQueueSubmit(g_queue, 1, &si, g_scratch_fence);
    if (r != VK_SUCCESS) vulkan_fail("Vulkan transfer submission failed (code %d)", r);
    r = g_vk.vkWaitForFences(g_device, 1, &g_scratch_fence, VK_TRUE, UINT64_MAX);
    if (r != VK_SUCCESS) vulkan_fail("Vulkan transfer wait failed (code %d)", r);
}

static int create_layouts_locked(void) {
    uint32_t lim_stage = g_props[g_selected].limits.maxPerStageDescriptorStorageBuffers;
    uint32_t lim_set = g_props[g_selected].limits.maxDescriptorSetStorageBuffers;
    uint32_t want = VULKAN_MAX_BINDINGS;
    if (lim_stage > 0 && lim_stage < want) want = lim_stage;
    if (lim_set > 0 && lim_set < want) want = lim_set;
    if (want < 1) want = 1;
    g_binding_count = want;
    VkDescriptorSetLayoutBinding bindings[VULKAN_MAX_BINDINGS];
    memset(bindings, 0, sizeof(bindings));
    for (uint32_t i = 0; i < g_binding_count; i++) {
        bindings[i].binding = i;
        bindings[i].descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
        bindings[i].descriptorCount = 1;
        bindings[i].stageFlags = VK_SHADER_STAGE_COMPUTE_BIT;
    }
    VkDescriptorSetLayoutCreateInfo dci;
    memset(&dci, 0, sizeof(dci));
    dci.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO;
    dci.bindingCount = g_binding_count;
    dci.pBindings = bindings;
    VkResult r = g_vk.vkCreateDescriptorSetLayout(g_device, &dci, NULL, &g_desc_layout);
    if (r != VK_SUCCESS) {
        snprintf(g_probe_err, sizeof(g_probe_err), "Vulkan descriptor set layout creation failed (code %d)", r);
        return 0;
    }
    VkPipelineLayoutCreateInfo pci;
    memset(&pci, 0, sizeof(pci));
    pci.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO;
    pci.setLayoutCount = 1;
    pci.pSetLayouts = &g_desc_layout;
    r = g_vk.vkCreatePipelineLayout(g_device, &pci, NULL, &g_pipeline_layout);
    if (r != VK_SUCCESS) {
        snprintf(g_probe_err, sizeof(g_probe_err), "Vulkan pipeline layout creation failed (code %d)", r);
        return 0;
    }
    return 1;
}

static void pipeline_cache_load_locked(const char *path, void **data_out, size_t *size_out) {
    *data_out = NULL;
    *size_out = 0;
    if (!path || !path[0] || !g_vk.vkCreatePipelineCache) return;
    FILE *f = fopen(path, "rb");
    if (!f) return;
    if (fseek(f, 0, SEEK_END) != 0) { fclose(f); return; }
    long sz = ftell(f);
    if (sz <= 0 || sz > (64L << 20)) { fclose(f); return; }
    if (fseek(f, 0, SEEK_SET) != 0) { fclose(f); return; }
    void *buf = malloc((size_t)sz);
    if (!buf) { fclose(f); return; }
    if (fread(buf, 1, (size_t)sz, f) != (size_t)sz) { free(buf); fclose(f); return; }
    fclose(f);
    *data_out = buf;
    *size_out = (size_t)sz;
}

static void pipeline_cache_save_locked(const char *path) {
    if (!path || !path[0] || !g_pipeline_cache || !g_vk.vkGetPipelineCacheData || !g_device) return;
    size_t sz = 0;
    if (g_vk.vkGetPipelineCacheData(g_device, g_pipeline_cache, &sz, NULL) != VK_SUCCESS || sz == 0) return;
    void *buf = malloc(sz);
    if (!buf) return;
    if (g_vk.vkGetPipelineCacheData(g_device, g_pipeline_cache, &sz, buf) != VK_SUCCESS) { free(buf); return; }
    FILE *f = fopen(path, "wb");
    if (f) {
        (void)fwrite(buf, 1, sz, f);
        fclose(f);
    }
    free(buf);
}

static int ensure_context_locked(void) {
    if (g_context_ready) return 1;
    if (!ensure_probe_locked() || g_device_count <= 0) {
        if (!g_probe_err[0]) snprintf(g_probe_err, sizeof(g_probe_err), "no Vulkan device is available");
        return 0;
    }
    if (g_selected < 0 || g_selected >= g_device_count) {
        snprintf(g_probe_err, sizeof(g_probe_err), "Vulkan device %lld is not available", (long long)g_selected);
        return 0;
    }
    VkPhysicalDevice pd = g_phys[g_selected];
    g_queue_family = g_compute_family[g_selected];
    g_mem = g_memprops[g_selected];
    g_max_threads = g_props[g_selected].limits.maxComputeWorkGroupInvocations;
    if (g_max_threads == 0) g_max_threads = 1024;
    g_max_group_x = max_group_x_for_props(&g_props[g_selected]);
    uint32_t gx = g_props[g_selected].limits.maxComputeWorkGroupCount[0];
    g_max_grid_x = gx > 0 ? gx : 65535;
    uint64_t align = (uint64_t)g_props[g_selected].limits.minStorageBufferOffsetAlignment;
    g_min_ssbo_align = align > 0 ? align : 16;
    if (g_min_ssbo_align & (g_min_ssbo_align - 1)) {
        // Round to the next power of two for simple alignment.
        uint64_t p = 16;
        while (p < g_min_ssbo_align && p < (1ULL << 30)) p <<= 1;
        g_min_ssbo_align = p;
    }
    if (g_min_ssbo_align < 8) g_min_ssbo_align = 8;
    g_subgroup = g_subgroup_size[g_selected] > 0 ? g_subgroup_size[g_selected] : 32;
    g_timestamp_period_ns = g_props[g_selected].limits.timestampPeriod > 0.0f
                                ? g_props[g_selected].limits.timestampPeriod : 0.0f;
    g_timestamps_ok = g_timestamp_bits[g_selected] > 0 && g_timestamp_period_ns > 0.0f &&
                      g_vk.vkCmdWriteTimestamp && g_vk.vkCmdResetQueryPool &&
                      g_vk.vkCreateQueryPool && g_vk.vkDestroyQueryPool &&
                      g_vk.vkGetQueryPoolResults;

    const char *exts[4];
    uint32_t next_ext = 0;
    int has_m4 = 0;
    if (g_vk.vkEnumerateDeviceExtensionProperties) {
        uint32_t n = 0;
        if (g_vk.vkEnumerateDeviceExtensionProperties(pd, NULL, &n, NULL) == VK_SUCCESS && n > 0 && n < 4096) {
            VkExtensionProperties *ep = (VkExtensionProperties *)calloc(n, sizeof(VkExtensionProperties));
            if (ep) {
                uint32_t got = n;
                if (g_vk.vkEnumerateDeviceExtensionProperties(pd, NULL, &got, ep) == VK_SUCCESS) {
                    int has_port = 0;
                    for (uint32_t i = 0; i < got; i++) {
                        if (strcmp(ep[i].extensionName, "VK_KHR_maintenance4") == 0) has_m4 = 1;
                        if (strcmp(ep[i].extensionName, "VK_KHR_portability_subset") == 0) has_port = 1;
                    }
                    if (has_port) exts[next_ext++] = "VK_KHR_portability_subset";
                }
                free(ep);
            }
        }
    }
    // SPIR-V LocalSizeId workgroup dimensions require Vulkan 1.3 or
    // VK_KHR_maintenance4 on the device. This runtime enables the extension
    // explicitly, so fail clearly instead of creating a pipeline that the
    // driver would reject.
    if (!has_m4) {
        snprintf(g_probe_err, sizeof(g_probe_err),
                 "Vulkan device does not support VK_KHR_maintenance4 (required for LocalSizeId workgroup sizes)");
        return 0;
    }
    exts[next_ext++] = "VK_KHR_maintenance4";

    float priority = 1.0f;
    VkDeviceQueueCreateInfo qci;
    memset(&qci, 0, sizeof(qci));
    qci.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO;
    qci.queueFamilyIndex = g_queue_family;
    qci.queueCount = 1;
    qci.pQueuePriorities = &priority;
    VkPhysicalDeviceFeatures enabled;
    memset(&enabled, 0, sizeof(enabled));
    enabled.shaderInt64 = g_feats[g_selected].shaderInt64;
    VkDeviceCreateInfo dci;
    memset(&dci, 0, sizeof(dci));
    dci.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO;
    dci.queueCreateInfoCount = 1;
    dci.pQueueCreateInfos = &qci;
    dci.enabledExtensionCount = next_ext;
    dci.ppEnabledExtensionNames = next_ext ? exts : NULL;
    dci.pEnabledFeatures = &enabled;
    VkResult r = g_vk.vkCreateDevice(pd, &dci, NULL, &g_device);
    if (r != VK_SUCCESS || !g_device) {
        g_device = NULL;
        snprintf(g_probe_err, sizeof(g_probe_err), "Vulkan device creation failed (code %d)", r);
        return 0;
    }
    g_vk.vkGetDeviceQueue(g_device, g_queue_family, 0, &g_queue);
    if (!g_queue) {
        snprintf(g_probe_err, sizeof(g_probe_err), "Vulkan compute queue is missing");
        return 0;
    }
    if (!create_layouts_locked()) return 0;

    VkCommandPoolCreateInfo cpci;
    memset(&cpci, 0, sizeof(cpci));
    cpci.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO;
    cpci.flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT;
    cpci.queueFamilyIndex = g_queue_family;
    r = g_vk.vkCreateCommandPool(g_device, &cpci, NULL, &g_cmd_pool);
    if (r != VK_SUCCESS) {
        snprintf(g_probe_err, sizeof(g_probe_err), "Vulkan command pool creation failed (code %d)", r);
        return 0;
    }
    r = g_vk.vkCreateCommandPool(g_device, &cpci, NULL, &g_scratch_pool);
    if (r != VK_SUCCESS) {
        snprintf(g_probe_err, sizeof(g_probe_err), "Vulkan transfer command pool creation failed (code %d)", r);
        return 0;
    }
    VkCommandBufferAllocateInfo cbai;
    memset(&cbai, 0, sizeof(cbai));
    cbai.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO;
    cbai.commandPool = g_scratch_pool;
    cbai.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY;
    cbai.commandBufferCount = 1;
    r = g_vk.vkAllocateCommandBuffers(g_device, &cbai, &g_scratch_cmd);
    if (r != VK_SUCCESS) {
        snprintf(g_probe_err, sizeof(g_probe_err), "Vulkan transfer command buffer creation failed (code %d)", r);
        return 0;
    }
    VkFenceCreateInfo fci;
    memset(&fci, 0, sizeof(fci));
    fci.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO;
    r = g_vk.vkCreateFence(g_device, &fci, NULL, &g_scratch_fence);
    if (r != VK_SUCCESS) {
        snprintf(g_probe_err, sizeof(g_probe_err), "Vulkan transfer fence creation failed (code %d)", r);
        return 0;
    }

    const char *cache_path = getenv("FLUX_VULKAN_PIPELINE_CACHE");
    if (g_vk.vkCreatePipelineCache) {
        void *init_data = NULL;
        size_t init_size = 0;
        pipeline_cache_load_locked(cache_path, &init_data, &init_size);
        VkPipelineCacheCreateInfo pcci;
        memset(&pcci, 0, sizeof(pcci));
        pcci.sType = VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO;
        pcci.initialDataSize = init_size;
        pcci.pInitialData = init_data;
        r = g_vk.vkCreatePipelineCache(g_device, &pcci, NULL, &g_pipeline_cache);
        free(init_data);
        if (r != VK_SUCCESS) g_pipeline_cache = 0;
    }
    g_context_ready = 1;
    return 1;
}

static VkPipeline get_pipeline_locked(int kernel_id, uint32_t group_x) {
    for (int i = 0; i < g_pipe_count; i++) {
        if (g_pipes[i].kernel == (uint32_t)kernel_id && g_pipes[i].group_x == group_x) {
            return g_pipes[i].pipeline;
        }
    }
    if (kernel_id < 0 || kernel_id >= g_kernel_count) vulkan_fail("invalid GPU kernel id");
    KernelMeta *m = &g_kernel_meta[kernel_id];
    if (!m->has_spec) {
        if (m->has_fixed && group_x != m->fixed[0]) {
            vulkan_fail("Vulkan kernel %d has a fixed local size of %u and cannot run with group size %u",
                        kernel_id, m->fixed[0], group_x);
        }
    }
    if (group_x > g_max_group_x) {
        vulkan_fail("GPU threadgroup size exceeds device limit");
    }
    char name[64];
    snprintf(name, sizeof(name), "flux_kernel_%d", kernel_id);
    uint32_t spec_values[3] = { group_x, 1, 1 };
    VkSpecializationMapEntry entries[3];
    VkSpecializationInfo spec;
    memset(&spec, 0, sizeof(spec));
    if (m->has_spec) {
        for (int axis = 0; axis < 3; axis++) {
            entries[axis].constantID = m->spec_id[axis];
            entries[axis].offset = (uint32_t)axis * 4u;
            entries[axis].size = 4;
        }
        spec.mapEntryCount = 3;
        spec.pMapEntries = entries;
        spec.dataSize = sizeof(spec_values);
        spec.pData = spec_values;
    }
    VkPipelineShaderStageCreateInfo stage;
    memset(&stage, 0, sizeof(stage));
    stage.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO;
    stage.stage = VK_SHADER_STAGE_COMPUTE_BIT;
    stage.module = g_shader_module;
    stage.pName = name;
    stage.pSpecializationInfo = m->has_spec ? &spec : NULL;
    VkComputePipelineCreateInfo ci;
    memset(&ci, 0, sizeof(ci));
    ci.sType = VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO;
    ci.stage = stage;
    ci.layout = g_pipeline_layout;
    ci.basePipelineHandle = VK_NULL_HANDLE;
    ci.basePipelineIndex = -1;
    VkPipeline pipeline = VK_NULL_HANDLE;
    VkResult r = g_vk.vkCreateComputePipelines(g_device, g_pipeline_cache, 1, &ci, NULL, &pipeline);
    if (r != VK_SUCCESS || !pipeline) {
        vulkan_fail("Vulkan compute pipeline creation failed for kernel %d (group size %u, code %d)",
                    kernel_id, group_x, r);
    }
    if (g_pipe_count == g_pipe_cap) {
        int cap = g_pipe_cap ? g_pipe_cap * 2 : 16;
        CachedPipeline *np = (CachedPipeline *)realloc(g_pipes, (size_t)cap * sizeof(CachedPipeline));
        if (!np) vulkan_fail("out of host memory for Vulkan pipeline cache");
        g_pipes = np;
        g_pipe_cap = cap;
    }
    g_pipes[g_pipe_count].kernel = (uint32_t)kernel_id;
    g_pipes[g_pipe_count].group_x = group_x;
    g_pipes[g_pipe_count].pipeline = pipeline;
    g_pipe_count++;
    return pipeline;
}

// ---------------------------------------------------------------------------
// SPIR-V parsing (entry points, SpecId decorations, execution modes)
// ---------------------------------------------------------------------------

static int parse_spirv_metadata(const uint32_t *w, size_t nwords, int expected_count,
                                KernelMeta *meta, char *err, size_t err_size,
                                int *out_needs_subgroup, int *out_needs_shuffle) {
    if (nwords < 5 || w[0] != 0x07230203u) {
        snprintf(err, err_size, "invalid SPIR-V module header");
        return 0;
    }
    SpecDecoration *decos = NULL;
    int ndecos = 0, cap_decos = 0;
    int found = 0;
    int needs_subgroup = 0, needs_shuffle = 0;
    for (size_t i = 5; i < nwords; ) {
        uint32_t ins = w[i];
        uint32_t wc = ins >> 16;
        uint32_t op = ins & 0xFFFFu;
        if (wc == 0 || i + wc > nwords) { snprintf(err, err_size, "truncated SPIR-V instruction"); goto fail; }
        if (op == 15 && wc >= 4) { // OpEntryPoint
            uint32_t model = w[i + 1];
            uint32_t fn = w[i + 2];
            char name[128];
            size_t ni = 0;
            for (uint32_t k = 0; k < wc - 3 && ni + 4 < sizeof(name); k++) {
                uint32_t word = w[i + 3 + k];
                for (int b = 0; b < 4 && ni + 1 < sizeof(name); b++) {
                    char c = (char)((word >> (8 * b)) & 0xFFu);
                    if (c == '\0') break;
                    name[ni++] = c;
                }
                if (ni > 0 && name[ni - 1] == '\0') break;
                // Stop when a NUL byte was present in this word.
                int has_nul = 0;
                for (int b = 0; b < 4; b++) if (((word >> (8 * b)) & 0xFFu) == 0) has_nul = 1;
                if (has_nul) break;
            }
            name[ni] = '\0';
            if (model == 5 && strncmp(name, "flux_kernel_", 12) == 0) {
                const char *p = name + 12;
                int idx = 0, ok = (*p != '\0');
                while (*p) {
                    if (*p < '0' || *p > '9') { ok = 0; break; }
                    idx = idx * 10 + (*p - '0');
                    if (idx > 1000000) { ok = 0; break; }
                    p++;
                }
                if (!ok) { snprintf(err, err_size, "invalid Vulkan kernel entry point name"); goto fail; }
                if (idx < 0 || idx >= expected_count) {
                    snprintf(err, err_size, "SPIR-V kernel index %d is out of range (count %d)", idx, expected_count);
                    goto fail;
                }
                if (meta[idx].entry_fn != 0) {
                    snprintf(err, err_size, "duplicate SPIR-V entry point flux_kernel_%d", idx);
                    goto fail;
                }
                meta[idx].entry_fn = fn;
                found++;
            }
        }
        if (op == 17 && wc >= 2) { // OpCapability
            if (w[i + 1] == 61) needs_subgroup = 1; // GroupNonUniform
            if (w[i + 1] == 65) needs_shuffle = 1;  // GroupNonUniformShuffle
        }
        i += wc;
    }
    // Decorations: SpecId (decoration 1).
    for (size_t i = 5; i < nwords; ) {
        uint32_t ins = w[i];
        uint32_t wc = ins >> 16;
        uint32_t op = ins & 0xFFFFu;
        if (wc == 0 || i + wc > nwords) break;
        if (op == 71 && wc >= 4) { // OpDecorate
            uint32_t target = w[i + 1];
            uint32_t dec = w[i + 2];
            if (dec == 1) {
                if (ndecos == cap_decos) {
                    int cap = cap_decos ? cap_decos * 2 : 32;
                    SpecDecoration *nd = (SpecDecoration *)realloc(decos, (size_t)cap * sizeof(SpecDecoration));
                    if (!nd) { snprintf(err, err_size, "out of host memory for Vulkan SPIR-V decorations"); goto fail; }
                    decos = nd;
                    cap_decos = cap;
                }
                decos[ndecos].target = target;
                decos[ndecos].spec_no = w[i + 3];
                ndecos++;
            }
        }
        i += wc;
    }
    // Execution modes.
    for (size_t i = 5; i < nwords; ) {
        uint32_t ins = w[i];
        uint32_t wc = ins >> 16;
        uint32_t op = ins & 0xFFFFu;
        if (wc == 0 || i + wc > nwords) break;
        if (op == 16 && wc >= 6) { // OpExecutionMode
            uint32_t fn = w[i + 1], mode = w[i + 2];
            if (mode == 17) { // LocalSize
                for (int k = 0; k < expected_count; k++) {
                    if (meta[k].entry_fn == fn) {
                        meta[k].has_fixed = 1;
                        meta[k].fixed[0] = w[i + 3];
                        meta[k].fixed[1] = w[i + 4];
                        meta[k].fixed[2] = w[i + 5];
                    }
                }
            }
        } else if (op == 331 && wc >= 6) { // OpExecutionModeId
            uint32_t fn = w[i + 1], mode = w[i + 2];
            if (mode == 38) { // LocalSizeId
                for (int k = 0; k < expected_count; k++) {
                    if (meta[k].entry_fn == fn) {
                        meta[k].has_spec_raw = 1;
                        meta[k].raw_spec[0] = w[i + 3];
                        meta[k].raw_spec[1] = w[i + 4];
                        meta[k].raw_spec[2] = w[i + 5];
                    }
                }
            }
        }
        i += wc;
    }
    if (found != expected_count) {
        snprintf(err, err_size, "SPIR-V module has %d flux kernels, expected %d", found, expected_count);
        goto fail;
    }
    for (int k = 0; k < expected_count; k++) {
        KernelMeta *m = &meta[k];
        if (m->entry_fn == 0) {
            snprintf(err, err_size, "SPIR-V entry point flux_kernel_%d is missing", k);
            goto fail;
        }
        if (m->has_spec_raw) {
            for (int axis = 0; axis < 3; axis++) {
                int f = 0;
                for (int d = 0; d < ndecos; d++) {
                    if (decos[d].target == m->raw_spec[axis]) {
                        m->spec_id[axis] = decos[d].spec_no;
                        f = 1;
                        break;
                    }
                }
                if (!f) {
                    snprintf(err, err_size, "SPIR-V LocalSizeId constant for kernel %d has no SpecId decoration", k);
                    goto fail;
                }
            }
            m->has_spec = 1;
        } else if (m->has_fixed && (m->fixed[0] == 0 || m->fixed[1] != 1 || m->fixed[2] != 1)) {
            snprintf(err, err_size, "Vulkan backend supports only 1-D non-zero LocalSize");
            goto fail;
        } else if (!m->has_fixed) {
            snprintf(err, err_size, "SPIR-V kernel %d has no LocalSize or LocalSizeId execution mode", k);
            goto fail;
        }
    }
    free(decos);
    if (out_needs_subgroup) *out_needs_subgroup = needs_subgroup;
    if (out_needs_shuffle) *out_needs_shuffle = needs_shuffle;
    return 1;
fail:
    free(decos);
    return 0;
}

// ---------------------------------------------------------------------------
// Batch and future helpers
// ---------------------------------------------------------------------------

static void destroy_batch_locked(VulkanBatch *b) {
    if (!b) return;
    for (int i = 0; i < b->ndpools; i++) {
        if (b->dpools[i].pool) g_vk.vkDestroyDescriptorPool(g_device, b->dpools[i].pool, NULL);
    }
    free(b->dpools);
    for (int i = 0; i < b->nchunks; i++) {
        if (b->chunks[i].buffer || b->chunks[i].mem) {
            destroy_buffer_obj_locked(b->chunks[i].buffer, b->chunks[i].mem, b->chunks[i].map);
        }
    }
    free(b->chunks);
    if (b->query && g_vk.vkDestroyQueryPool) g_vk.vkDestroyQueryPool(g_device, b->query, NULL);
    if (b->fence) g_vk.vkDestroyFence(g_device, b->fence, NULL);
    if (b->cmd) g_vk.vkFreeCommandBuffers(g_device, g_cmd_pool, 1, &b->cmd);
    free(b);
}

static void finish_batch_recording_locked(VulkanBatch *b) {
    if (b->ts_enabled && b->has_query && g_vk.vkCmdWriteTimestamp) {
        g_vk.vkCmdWriteTimestamp(b->cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, b->query, 1);
    }
    VkResult r = g_vk.vkEndCommandBuffer(b->cmd);
    if (r != VK_SUCCESS) vulkan_fail("Vulkan command buffer end failed (code %d)", r);
    uint64_t now = now_ns();
    b->cpu_elapsed_ns = now > b->cpu_start_ns ? now - b->cpu_start_ns : 0;
}

static uint64_t read_batch_timing_locked(VulkanBatch *b) {
    uint64_t gpu_ns = 0;
    if (b->ts_enabled && b->has_query && g_vk.vkGetQueryPoolResults) {
        uint64_t ts[2] = {0, 0};
        VkResult r = g_vk.vkGetQueryPoolResults(g_device, b->query, 0, 2, sizeof(ts), ts,
                                               sizeof(uint64_t), VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT);
        if (r == VK_SUCCESS && ts[1] > ts[0]) {
            double ns = (double)(ts[1] - ts[0]) * (double)g_timestamp_period_ns;
            if (ns > 0.0) gpu_ns = (uint64_t)(ns + 0.5);
        }
    }
    // Host elapsed time is not a GPU timestamp; report 0 when the device or
    // driver cannot provide timestamp queries.
    return gpu_ns;
}

static int wait_batch_fence_locked(VulkanBatch *b) {
    VkResult r = g_vk.vkWaitForFences(g_device, 1, &b->fence, VK_TRUE, UINT64_MAX);
    return r == VK_SUCCESS;
}

static void finalize_future_locked(VulkanFuture *f) {
    if (!f || f->finished) return;
    if (f->batch) {
        uint64_t ns = read_batch_timing_locked(f->batch);
        f->gpu_ns = ns;
        g_last_gpu_ns = ns;
        destroy_batch_locked(f->batch);
        f->batch = NULL;
    }
    f->finished = 1;
    f->failed = 0;
}

// Waits for all submitted/recorded work and releases transient batch resources.
// Completed futures stay valid by token until their slot is reused.
static void drain_all_locked(void) {
    if (g_batch) {
        VulkanBatch *b = g_batch;
        g_batch = NULL;
        if (b->launch_count > 0) {
            finish_batch_recording_locked(b);
            VkSubmitInfo si;
            memset(&si, 0, sizeof(si));
            si.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO;
            si.commandBufferCount = 1;
            si.pCommandBuffers = &b->cmd;
            VkResult r = g_vk.vkQueueSubmit(g_queue, 1, &si, b->fence);
            if (r != VK_SUCCESS) vulkan_fail("Vulkan queue submission failed (code %d)", r);
            if (!wait_batch_fence_locked(b)) vulkan_fail("Vulkan queue wait failed");
            uint64_t ns = read_batch_timing_locked(b);
            g_last_gpu_ns = ns;
        }
        destroy_batch_locked(b);
    }
    for (int i = 0; i < VULKAN_MAX_FUTURES; i++) {
        VulkanFuture *f = &g_futures[i];
        if (!f->used || !f->batch || f->finished) continue;
        if (!wait_batch_fence_locked(f->batch)) vulkan_fail("Vulkan future wait failed");
        finalize_future_locked(f);
    }
}

static VulkanFuture *future_decode_locked(int64_t token) {
    if (token <= 0) return NULL;
    uint64_t u = (uint64_t)token;
    uint64_t slot_plus = u & 0xFFFFULL;
    uint32_t gen = (uint32_t)(u >> 16);
    if (slot_plus == 0 || gen == 0) return NULL;
    size_t idx = (size_t)(slot_plus - 1);
    if (idx >= VULKAN_MAX_FUTURES) return NULL;
    VulkanFuture *f = &g_futures[idx];
    if (!f->used || f->gen != gen) return NULL;
    return f;
}

static uint32_t align_up_u32(uint64_t v, uint64_t a) {
    return (uint32_t)(((v + a - 1) / a) * a);
}

static VulkanBatch *new_batch_locked(void) {
    VulkanBatch *b = (VulkanBatch *)calloc(1, sizeof(VulkanBatch));
    if (!b) vulkan_fail("out of host memory for Vulkan batch");
    VkCommandBufferAllocateInfo cbai;
    memset(&cbai, 0, sizeof(cbai));
    cbai.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO;
    cbai.commandPool = g_cmd_pool;
    cbai.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY;
    cbai.commandBufferCount = 1;
    VkResult r = g_vk.vkAllocateCommandBuffers(g_device, &cbai, &b->cmd);
    if (r != VK_SUCCESS) vulkan_fail("Vulkan command buffer allocation failed (code %d)", r);
    VkFenceCreateInfo fci;
    memset(&fci, 0, sizeof(fci));
    fci.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO;
    r = g_vk.vkCreateFence(g_device, &fci, NULL, &b->fence);
    if (r != VK_SUCCESS) vulkan_fail("Vulkan fence creation failed (code %d)", r);
    if (g_timestamps_ok) {
        VkQueryPoolCreateInfo qpci;
        memset(&qpci, 0, sizeof(qpci));
        qpci.sType = VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO;
        qpci.queryType = VK_QUERY_TYPE_TIMESTAMP;
        qpci.queryCount = 2;
        r = g_vk.vkCreateQueryPool(g_device, &qpci, NULL, &b->query);
        if (r == VK_SUCCESS && b->query) {
            b->has_query = 1;
            b->ts_enabled = 1;
        }
    }
    VkCommandBufferBeginInfo bi;
    memset(&bi, 0, sizeof(bi));
    bi.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO;
    bi.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
    r = g_vk.vkBeginCommandBuffer(b->cmd, &bi);
    if (r != VK_SUCCESS) vulkan_fail("Vulkan command buffer begin failed (code %d)", r);
    b->cpu_start_ns = now_ns();
    // Make host writes, staging/fill transfers and earlier shader writes
    // visible to compute dispatches in this batch.
    VkMemoryBarrier hb;
    memset(&hb, 0, sizeof(hb));
    hb.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER;
    hb.srcAccessMask = VK_ACCESS_HOST_WRITE_BIT | VK_ACCESS_TRANSFER_WRITE_BIT | VK_ACCESS_SHADER_WRITE_BIT;
    hb.dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT;
    g_vk.vkCmdPipelineBarrier(b->cmd,
                              VK_PIPELINE_STAGE_HOST_BIT | VK_PIPELINE_STAGE_TRANSFER_BIT |
                                  VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                              VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, 0,
                              1, &hb, 0, NULL, 0, NULL);
    if (b->ts_enabled) {
        g_vk.vkCmdResetQueryPool(b->cmd, b->query, 0, 2);
        g_vk.vkCmdWriteTimestamp(b->cmd, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, b->query, 0);
    }
    return b;
}

static VkDescriptorSet alloc_descriptor_set_locked(VulkanBatch *b) {
    DescPoolChunk *chunk = NULL;
    if (b->ndpools > 0 && b->dpools[b->ndpools - 1].used < VULKAN_SETS_PER_POOL) {
        chunk = &b->dpools[b->ndpools - 1];
    }
    if (!chunk) {
        if (b->ndpools == b->cap_dpools) {
            int cap = b->cap_dpools ? b->cap_dpools * 2 : 4;
            DescPoolChunk *np = (DescPoolChunk *)realloc(b->dpools, (size_t)cap * sizeof(DescPoolChunk));
            if (!np) vulkan_fail("out of host memory for Vulkan descriptor pools");
            b->dpools = np;
            b->cap_dpools = cap;
        }
        VkDescriptorPoolSize psz;
        psz.type = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
        psz.descriptorCount = VULKAN_SETS_PER_POOL * g_binding_count;
        VkDescriptorPoolCreateInfo dpci;
        memset(&dpci, 0, sizeof(dpci));
        dpci.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO;
        dpci.maxSets = VULKAN_SETS_PER_POOL;
        dpci.poolSizeCount = 1;
        dpci.pPoolSizes = &psz;
        VkDescriptorPool pool = 0;
        VkResult r = g_vk.vkCreateDescriptorPool(g_device, &dpci, NULL, &pool);
        if (r != VK_SUCCESS) vulkan_fail("Vulkan descriptor pool creation failed (code %d)", r);
        chunk = &b->dpools[b->ndpools++];
        chunk->pool = pool;
        chunk->used = 0;
    }
    VkDescriptorSetAllocateInfo ai;
    memset(&ai, 0, sizeof(ai));
    ai.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO;
    ai.descriptorPool = chunk->pool;
    ai.descriptorSetCount = 1;
    ai.pSetLayouts = &g_desc_layout;
    VkDescriptorSet set = 0;
    VkResult r = g_vk.vkAllocateDescriptorSets(g_device, &ai, &set);
    if (r != VK_SUCCESS || !set) vulkan_fail("Vulkan descriptor set allocation failed (code %d)", r);
    chunk->used++;
    return set;
}

static uint8_t *args_chunk_alloc_locked(VulkanBatch *b, VkDeviceSize bytes, VkBuffer *out_buf,
                                        VkDeviceSize *out_offset) {
    uint64_t max_align = g_min_ssbo_align;
    uint64_t offset = 0;
    ArgsChunk *chunk = NULL;
    if (b->nchunks > 0) {
        ArgsChunk *last = &b->chunks[b->nchunks - 1];
        offset = ((uint64_t)last->used + max_align - 1) / max_align * max_align;
        if (offset + bytes <= last->capacity) chunk = last;
    }
    if (!chunk) {
        if (b->nchunks == b->cap_chunks) {
            int cap = b->cap_chunks ? b->cap_chunks * 2 : 4;
            ArgsChunk *nc = (ArgsChunk *)realloc(b->chunks, (size_t)cap * sizeof(ArgsChunk));
            if (!nc) vulkan_fail("out of host memory for Vulkan argument chunks");
            b->chunks = nc;
            b->cap_chunks = cap;
        }
        VkDeviceSize capacity = 65536;
        if (capacity < bytes + (VkDeviceSize)max_align) capacity = bytes + (VkDeviceSize)max_align;
        VkBuffer buf = 0;
        VkDeviceMemory mem = 0;
        void *map = NULL;
        VkResult r = create_buffer_obj_locked(capacity, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, 1,
                                              &buf, &mem, &map, NULL, NULL, NULL);
        if (r != VK_SUCCESS || !map) {
            vulkan_fail("Vulkan argument buffer allocation failed (code %d)", r);
        }
        chunk = &b->chunks[b->nchunks++];
        memset(chunk, 0, sizeof(*chunk));
        chunk->buffer = buf;
        chunk->mem = mem;
        chunk->map = (uint8_t *)map;
        chunk->capacity = capacity;
        chunk->used = 0;
        offset = 0;
    }
    chunk->used = offset + bytes;
    *out_buf = chunk->buffer;
    *out_offset = offset;
    return chunk->map + offset;
}

// ---------------------------------------------------------------------------
// Public backend operations
// ---------------------------------------------------------------------------

static int vulkan_available(void) {
    if (gpu_disabled_env()) return 0;
    pthread_mutex_lock(&g_lock);
    int ok = ensure_probe_locked() && g_device_count > 0;
    pthread_mutex_unlock(&g_lock);
    return ok ? 1 : 0;
}

static int64_t vulkan_device_count(void) {
    if (gpu_disabled_env()) return 0;
    pthread_mutex_lock(&g_lock);
    ensure_probe_locked();
    int64_t n = g_probe_ok ? g_device_count : 0;
    pthread_mutex_unlock(&g_lock);
    return n;
}

static int vulkan_select_device(int64_t index) {
    if (gpu_disabled_env()) return 0;
    pthread_mutex_lock(&g_lock);
    int ok = 0;
    if (ensure_probe_locked() && index >= 0 && index < g_device_count) {
        if (!(g_context_ready || g_ready) || index == g_selected) {
            g_selected = index;
            g_subgroup = g_subgroup_size[(int)index] > 0 ? g_subgroup_size[(int)index] : 32;
            ok = 1;
        }
    }
    pthread_mutex_unlock(&g_lock);
    return ok;
}

static int64_t vulkan_device_index(void) {
    pthread_mutex_lock(&g_lock);
    ensure_probe_locked();
    int64_t idx = (g_probe_ok && g_device_count > 0) ? g_selected : -1;
    pthread_mutex_unlock(&g_lock);
    return idx;
}

static int vulkan_caps(FluxGpuCaps *out) {
    if (!out) return 0;
    memset(out, 0, sizeof(*out));
    out->selected_device = -1;
    if (gpu_disabled_env()) return 0;
    pthread_mutex_lock(&g_lock);
    if (!ensure_probe_locked() || g_device_count <= 0 || g_selected < 0 || g_selected >= g_device_count) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    const VkPhysicalDeviceProperties *p = &g_props[g_selected];
    const VkPhysicalDeviceMemoryProperties *mp = &g_memprops[g_selected];
    out->available = 1;
    out->device_count = g_device_count;
    out->selected_device = g_selected;
    out->unified_memory = memory_props_has_unified(mp) ? 1 : 0;
    out->max_threads_per_group = max_group_x_for_props(p);
    out->max_shared_bytes = p->limits.maxComputeSharedMemorySize;
    out->subgroup_size = g_subgroup_size[g_selected] > 0 ? g_subgroup_size[g_selected] : 32;
    out->global_bytes = (int64_t)memory_props_total(mp);
    out->max_threads_dim[0] = p->limits.maxComputeWorkGroupSize[0];
    out->max_threads_dim[1] = p->limits.maxComputeWorkGroupSize[1];
    out->max_threads_dim[2] = p->limits.maxComputeWorkGroupSize[2];
    out->compute_capability_major = cap_major(p->apiVersion);
    out->compute_capability_minor = cap_minor(p->apiVersion);
    out->api_version = (int64_t)p->apiVersion;
    out->multiprocessor_count = 0;
    strncpy(out->device_name, p->deviceName, sizeof(out->device_name) - 1);
    out->device_name[sizeof(out->device_name) - 1] = '\0';
    pthread_mutex_unlock(&g_lock);
    return 1;
}

static void vulkan_init_text(const char *source, int count) {
    (void)source; (void)count;
    vulkan_fail("Vulkan backend expects SPIR-V binary kernels (use __flux_gpu_init_binary)");
}

// Validation hooks run when generated code registers kernels, before the
// deferred backend context is created at the first launch.
static void vulkan_validate_text_init(const char *source, int count) {
    (void)source; (void)count;
    vulkan_fail("Vulkan backend expects SPIR-V binary kernels (use __flux_gpu_init_binary)");
}

static void vulkan_validate_binary_init(const uint8_t *data, uint64_t len, int count) {
    if (!data || len == 0 || (len % 4) != 0 || count < 0) {
        vulkan_fail("invalid Vulkan SPIR-V kernel binary");
    }
    if (count > VULKAN_MAX_KERNELS) {
        vulkan_fail("Vulkan kernel count exceeds runtime limit");
    }
    size_t nwords = (size_t)(len / 4);
    uint32_t *words = (uint32_t *)malloc((size_t)len);
    if (!words) vulkan_fail("out of host memory for Vulkan SPIR-V module");
    memcpy(words, data, (size_t)len);
    KernelMeta *meta = (KernelMeta *)calloc((size_t)(count > 0 ? count : 1), sizeof(KernelMeta));
    if (!meta) {
        free(words);
        vulkan_fail("out of host memory for Vulkan kernel table");
    }
    char err[256];
    err[0] = '\0';
    int needs_subgroup = 0, needs_shuffle = 0;
    int ok = parse_spirv_metadata(words, nwords, count, meta, err, sizeof(err),
                                  &needs_subgroup, &needs_shuffle);
    free(meta);
    free(words);
    if (!ok) {
        vulkan_fail("Vulkan SPIR-V validation failed: %s", err[0] ? err : "invalid module");
    }
}

static void vulkan_init_binary(const uint8_t *data, uint64_t len, int count) {
    if (!data || len == 0 || (len % 4) != 0 || count < 0) {
        vulkan_fail("invalid Vulkan SPIR-V kernel binary");
    }
    pthread_mutex_lock(&g_lock);
    if (g_ready) {
        pthread_mutex_unlock(&g_lock);
        return;
    }
    if (!ensure_context_locked()) {
        char e[512];
        snprintf(e, sizeof(e), "%s", g_probe_err[0] ? g_probe_err : "no Vulkan device is available");
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("Vulkan backend unavailable: %s", e);
        return;
    }
    if (!g_feats[g_selected].shaderInt64) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("Vulkan backend unavailable: device does not support shaderInt64");
        return;
    }
    if (count > VULKAN_MAX_KERNELS) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("Vulkan kernel count exceeds runtime limit");
        return;
    }
    size_t nwords = (size_t)(len / 4);
    uint32_t *words = (uint32_t *)malloc((size_t)len);
    if (!words) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("out of host memory for Vulkan SPIR-V module");
        return;
    }
    memcpy(words, data, (size_t)len);
    KernelMeta *meta = (KernelMeta *)calloc((size_t)(count > 0 ? count : 1), sizeof(KernelMeta));
    if (!meta) {
        free(words);
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("out of host memory for Vulkan kernel table");
        return;
    }
    char err[256];
    err[0] = '\0';
    int needs_subgroup = 0, needs_shuffle = 0;
    if (!parse_spirv_metadata(words, nwords, count, meta, err, sizeof(err),
                              &needs_subgroup, &needs_shuffle)) {
        free(meta);
        free(words);
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("Vulkan SPIR-V validation failed: %s", err[0] ? err : "invalid module");
        return;
    }
    if (g_subgroup_props_known[g_selected] && (needs_subgroup || needs_shuffle)) {
        uint32_t sop = g_subgroup_ops[g_selected];
        VkShaderStageFlags stages = g_subgroup_stages[g_selected];
        const char *subgroup_err = NULL;
        if (!(stages & VK_SHADER_STAGE_COMPUTE_BIT)) {
            subgroup_err = "Vulkan device does not support subgroup operations in compute shaders";
        } else if (needs_subgroup && !(sop & 0x1u)) {
            subgroup_err = "Vulkan device does not support basic subgroup operations";
        } else if (needs_shuffle && !(sop & 0x10u)) {
            subgroup_err = "Vulkan device does not support subgroup shuffle operations";
        }
        if (subgroup_err) {
            free(meta);
            free(words);
            pthread_mutex_unlock(&g_lock);
            vulkan_fail("Vulkan backend unavailable: %s", subgroup_err);
            return;
        }
    }
    VkShaderModuleCreateInfo smci;
    memset(&smci, 0, sizeof(smci));
    smci.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO;
    smci.codeSize = (size_t)len;
    smci.pCode = words;
    VkShaderModule module = VK_NULL_HANDLE;
    VkResult r = g_vk.vkCreateShaderModule(g_device, &smci, NULL, &module);
    if (r != VK_SUCCESS || !module) {
        free(meta);
        free(words);
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("Vulkan shader module creation failed (code %d)", r);
        return;
    }
    g_shader_module = module;
    g_spirv_words = words;
    g_spirv_word_count = nwords;
    g_kernel_meta = meta;
    g_kernel_count = count;
    g_ready = 1;
    pthread_mutex_unlock(&g_lock);
}

static VulkanBuf *decode_buf_locked(long handle, size_t *out_idx) {
    if (handle <= 0 || !g_bufs) return NULL;
    uint64_t u = (uint64_t)handle;
    uint64_t slot_plus = u & 0xFFFFFFFFULL;
    uint32_t gen = (uint32_t)(u >> 32);
    if (slot_plus == 0 || gen == 0) return NULL;
    size_t idx = (size_t)(slot_plus - 1);
    if (idx >= g_buf_count) return NULL;
    VulkanBuf *b = &g_bufs[idx];
    if (!b->live || b->gen != gen) return NULL;
    if (out_idx) *out_idx = idx;
    return b;
}

static long vulkan_alloc(uint64_t count, uint64_t elem_size) {
    pthread_mutex_lock(&g_lock);
    if (!ensure_context_locked()) {
        char e[512];
        snprintf(e, sizeof(e), "%s", g_probe_err[0] ? g_probe_err : "no Vulkan device is available");
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("Vulkan backend unavailable: %s", e);
        return 0;
    }
    if (elem_size == 0) elem_size = 1;
    if (count > UINT64_MAX / elem_size) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("GPU allocation size overflow");
        return 0;
    }
    uint64_t bytes = count * elem_size;
    if (bytes == 0) bytes = 1;
    VkBufferUsageFlags usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT |
                               VK_BUFFER_USAGE_TRANSFER_SRC_BIT |
                               VK_BUFFER_USAGE_TRANSFER_DST_BIT;
    VkBuffer buf = 0;
    VkDeviceMemory mem = 0;
    void *map = NULL;
    VkMemoryPropertyFlags props = 0;
    VkDeviceSize alloc_size = 0;
    VkResult r = create_buffer_obj_locked((VkDeviceSize)bytes, usage, 0, &buf, &mem, &map,
                                          &props, &alloc_size, NULL);
    if (r != VK_SUCCESS) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("Vulkan buffer allocation failed (code %d)", r);
        return 0;
    }
    size_t idx = 0;
    if (g_free_len > 0) {
        idx = (size_t)g_free_slots[--g_free_len];
    } else {
        if (g_buf_count >= VULKAN_MAX_SLOTS) {
            destroy_buffer_obj_locked(buf, mem, map);
            pthread_mutex_unlock(&g_lock);
            vulkan_fail("too many live Vulkan buffers");
            return 0;
        }
        if (g_buf_count == g_buf_cap) {
            size_t cap = g_buf_cap ? g_buf_cap * 2 : 64;
            if (cap > VULKAN_MAX_SLOTS) cap = VULKAN_MAX_SLOTS;
            VulkanBuf *nb = (VulkanBuf *)realloc(g_bufs, cap * sizeof(VulkanBuf));
            if (!nb) {
                destroy_buffer_obj_locked(buf, mem, map);
                pthread_mutex_unlock(&g_lock);
                vulkan_fail("out of host memory for Vulkan buffer table");
                return 0;
            }
            memset(nb + g_buf_cap, 0, (cap - g_buf_cap) * sizeof(VulkanBuf));
            g_bufs = nb;
            g_buf_cap = cap;
        }
        idx = g_buf_count++;
    }
    VulkanBuf *b = &g_bufs[idx];
    uint32_t gen = b->gen + 1;
    if (gen == 0 || gen > 0x7FFFFFFFU) gen = 1;
    memset(b, 0, sizeof(*b));
    b->gen = gen;
    b->buffer = buf;
    b->mem = mem;
    b->map = map;
    b->alloc_size = alloc_size;
    b->count = count;
    b->bytes = bytes;
    b->props = props;
    b->live = 1;
    long handle = (long)(((uint64_t)gen << 32) | (uint64_t)(idx + 1));
    pthread_mutex_unlock(&g_lock);
    return handle;
}

static void vulkan_free(long handle) {
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    VulkanBuf *b = decode_buf_locked(handle, &idx);
    if (!b) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("invalid GPU buffer handle in free");
        return;
    }
    drain_all_locked();
    b = &g_bufs[idx];
    destroy_buffer_obj_locked(b->buffer, b->mem, b->map);
    b->buffer = 0;
    b->mem = 0;
    b->map = NULL;
    b->alloc_size = 0;
    b->count = 0;
    b->bytes = 0;
    b->live = 0;
    if (g_free_len == g_free_cap) {
        size_t cap = g_free_cap ? g_free_cap * 2 : 64;
        uint32_t *ns = (uint32_t *)realloc(g_free_slots, cap * sizeof(uint32_t));
        if (ns) {
            g_free_slots = ns;
            g_free_cap = cap;
        }
    }
    if (g_free_len < g_free_cap) g_free_slots[g_free_len++] = (uint32_t)idx;
    pthread_mutex_unlock(&g_lock);
}

static int buf_direct_coherent(const VulkanBuf *b) {
    return b->map && ((b->props & (VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT)) ==
                      (VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT));
}

static void create_staging_locked(VkDeviceSize size, VkBufferUsageFlags usage,
                                  VkBuffer *buf, VkDeviceMemory *mem, void **map) {
    VkResult r = create_buffer_obj_locked(size, usage, 1, buf, mem, map, NULL, NULL, NULL);
    if (r != VK_SUCCESS || !*map) {
        vulkan_fail("Vulkan staging buffer allocation failed (code %d)", r);
    }
}

static void staging_write_copy_locked(VkBuffer dst, uint64_t dst_offset, const void *data, size_t bytes) {
    if (bytes == 0) return;
    VkBuffer sbuf = 0;
    VkDeviceMemory smem = 0;
    void *smap = NULL;
    create_staging_locked((VkDeviceSize)bytes, VK_BUFFER_USAGE_TRANSFER_SRC_BIT, &sbuf, &smem, &smap);
    memcpy(smap, data, bytes);
    scratch_begin_locked();
    VkMemoryBarrier hb;
    memset(&hb, 0, sizeof(hb));
    hb.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER;
    hb.srcAccessMask = VK_ACCESS_HOST_WRITE_BIT;
    hb.dstAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
    g_vk.vkCmdPipelineBarrier(g_scratch_cmd, VK_PIPELINE_STAGE_HOST_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                              0, 1, &hb, 0, NULL, 0, NULL);
    VkBufferCopy region;
    region.srcOffset = 0;
    region.dstOffset = (VkDeviceSize)dst_offset;
    region.size = (VkDeviceSize)bytes;
    g_vk.vkCmdCopyBuffer(g_scratch_cmd, sbuf, dst, 1, &region);
    scratch_submit_wait_locked();
    destroy_buffer_obj_locked(sbuf, smem, smap);
}

static void staging_read_copy_locked(VkBuffer src, uint64_t src_offset, void *data, size_t bytes) {
    if (bytes == 0) return;
    VkBuffer sbuf = 0;
    VkDeviceMemory smem = 0;
    void *smap = NULL;
    create_staging_locked((VkDeviceSize)bytes, VK_BUFFER_USAGE_TRANSFER_DST_BIT, &sbuf, &smem, &smap);
    scratch_begin_locked();
    VkMemoryBarrier rb;
    memset(&rb, 0, sizeof(rb));
    rb.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER;
    rb.srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT | VK_ACCESS_TRANSFER_WRITE_BIT | VK_ACCESS_HOST_WRITE_BIT;
    rb.dstAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
    g_vk.vkCmdPipelineBarrier(g_scratch_cmd,
                              VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT | VK_PIPELINE_STAGE_TRANSFER_BIT |
                                  VK_PIPELINE_STAGE_HOST_BIT,
                              VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 1, &rb, 0, NULL, 0, NULL);
    VkBufferCopy region;
    region.srcOffset = (VkDeviceSize)src_offset;
    region.dstOffset = 0;
    region.size = (VkDeviceSize)bytes;
    g_vk.vkCmdCopyBuffer(g_scratch_cmd, src, sbuf, 1, &region);
    scratch_submit_wait_locked();
    memcpy(data, smap, bytes);
    destroy_buffer_obj_locked(sbuf, smem, smap);
}

static void fill_u32_locked(long handle, uint64_t count, uint32_t bits) {
    size_t idx = 0;
    VulkanBuf *b = decode_buf_locked(handle, &idx);
    if (!b) { pthread_mutex_unlock(&g_lock); vulkan_fail("invalid GPU buffer handle"); return; }
    if (count > b->count) { pthread_mutex_unlock(&g_lock); vulkan_fail("GPU fill out of bounds"); return; }
    if (count == 0) { pthread_mutex_unlock(&g_lock); return; }
    drain_all_locked();
    b = &g_bufs[idx];
    if (buf_direct_coherent(b) && b->alloc_size >= count * 4) {
        uint32_t *p = (uint32_t *)b->map;
        for (uint64_t i = 0; i < count; i++) p[i] = bits;
    } else {
        scratch_begin_locked();
        g_vk.vkCmdFillBuffer(g_scratch_cmd, b->buffer, 0, (VkDeviceSize)count * 4, bits);
        scratch_submit_wait_locked();
    }
    pthread_mutex_unlock(&g_lock);
}

static void vulkan_fill_f32(long handle, uint64_t count, float value) {
    uint32_t bits = 0;
    memcpy(&bits, &value, sizeof(bits));
    pthread_mutex_lock(&g_lock);
    fill_u32_locked(handle, count, bits);
}

static void vulkan_fill_i32(long handle, uint64_t count, int32_t value) {
    uint32_t bits = 0;
    memcpy(&bits, &value, sizeof(bits));
    pthread_mutex_lock(&g_lock);
    fill_u32_locked(handle, count, bits);
}

static void vulkan_fill_u32(long handle, uint64_t count, uint32_t value) {
    pthread_mutex_lock(&g_lock);
    fill_u32_locked(handle, count, value);
}

static void vulkan_fill_f64(long handle, uint64_t count, double value) {
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    VulkanBuf *b = decode_buf_locked(handle, &idx);
    if (!b) { pthread_mutex_unlock(&g_lock); vulkan_fail("invalid GPU buffer handle"); return; }
    if (count > b->count) { pthread_mutex_unlock(&g_lock); vulkan_fail("GPU fill out of bounds"); return; }
    if (count == 0) { pthread_mutex_unlock(&g_lock); return; }
    drain_all_locked();
    b = &g_bufs[idx];
    if (buf_direct_coherent(b) && b->alloc_size >= count * 8) {
        double *p = (double *)b->map;
        for (uint64_t i = 0; i < count; i++) p[i] = value;
    } else {
        const uint64_t chunk_elems = 4096;
        uint64_t chunk = count < chunk_elems ? count : chunk_elems;
        VkBuffer sbuf = 0;
        VkDeviceMemory smem = 0;
        void *smap = NULL;
        create_staging_locked((VkDeviceSize)(chunk * 8), VK_BUFFER_USAGE_TRANSFER_SRC_BIT, &sbuf, &smem, &smap);
        double *sd = (double *)smap;
        for (uint64_t i = 0; i < chunk; i++) sd[i] = value;
        uint64_t done = 0;
        while (done < count) {
            uint64_t n = count - done;
            if (n > chunk) n = chunk;
            scratch_begin_locked();
            VkBufferCopy region;
            region.srcOffset = 0;
            region.dstOffset = (VkDeviceSize)(done * 8);
            region.size = (VkDeviceSize)(n * 8);
            g_vk.vkCmdCopyBuffer(g_scratch_cmd, sbuf, b->buffer, 1, &region);
            scratch_submit_wait_locked();
            done += n;
        }
        destroy_buffer_obj_locked(sbuf, smem, smap);
    }
    pthread_mutex_unlock(&g_lock);
}

static void vulkan_write_f32(long handle, uint64_t index, float value) {
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    VulkanBuf *b = decode_buf_locked(handle, &idx);
    if (!b) { pthread_mutex_unlock(&g_lock); vulkan_fail("invalid GPU buffer handle"); return; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); vulkan_fail("GPU buffer index out of bounds"); return; }
    drain_all_locked();
    b = &g_bufs[idx];
    if (buf_direct_coherent(b)) memcpy((uint8_t *)b->map + index * 4, &value, 4);
    else staging_write_copy_locked(b->buffer, index * 4, &value, 4);
    pthread_mutex_unlock(&g_lock);
}

static void vulkan_write_i32(long handle, uint64_t index, int32_t value) {
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    VulkanBuf *b = decode_buf_locked(handle, &idx);
    if (!b) { pthread_mutex_unlock(&g_lock); vulkan_fail("invalid GPU buffer handle"); return; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); vulkan_fail("GPU buffer index out of bounds"); return; }
    drain_all_locked();
    b = &g_bufs[idx];
    if (buf_direct_coherent(b)) memcpy((uint8_t *)b->map + index * 4, &value, 4);
    else staging_write_copy_locked(b->buffer, index * 4, &value, 4);
    pthread_mutex_unlock(&g_lock);
}

static void vulkan_write_u32(long handle, uint64_t index, uint32_t value) {
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    VulkanBuf *b = decode_buf_locked(handle, &idx);
    if (!b) { pthread_mutex_unlock(&g_lock); vulkan_fail("invalid GPU buffer handle"); return; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); vulkan_fail("GPU buffer index out of bounds"); return; }
    drain_all_locked();
    b = &g_bufs[idx];
    if (buf_direct_coherent(b)) memcpy((uint8_t *)b->map + index * 4, &value, 4);
    else staging_write_copy_locked(b->buffer, index * 4, &value, 4);
    pthread_mutex_unlock(&g_lock);
}

static void vulkan_write_f64(long handle, uint64_t index, double value) {
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    VulkanBuf *b = decode_buf_locked(handle, &idx);
    if (!b) { pthread_mutex_unlock(&g_lock); vulkan_fail("invalid GPU buffer handle"); return; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); vulkan_fail("GPU buffer index out of bounds"); return; }
    drain_all_locked();
    b = &g_bufs[idx];
    if (buf_direct_coherent(b)) memcpy((uint8_t *)b->map + index * 8, &value, 8);
    else staging_write_copy_locked(b->buffer, index * 8, &value, 8);
    pthread_mutex_unlock(&g_lock);
}

static void vulkan_upload(long handle, const void *src, uint64_t count, uint64_t elem_size) {
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    VulkanBuf *b = decode_buf_locked(handle, &idx);
    if (!b) { pthread_mutex_unlock(&g_lock); vulkan_fail("invalid GPU buffer handle"); return; }
    if (elem_size != 4 || count != b->count || count * elem_size != b->bytes) {
        pthread_mutex_unlock(&g_lock); vulkan_fail("GPU upload length or element size mismatch"); return;
    }
    if (b->bytes == 0) { pthread_mutex_unlock(&g_lock); return; }
    drain_all_locked();
    b = &g_bufs[idx];
    if (buf_direct_coherent(b) && b->alloc_size >= b->bytes) {
        memcpy(b->map, src, (size_t)b->bytes);
    } else {
        const uint64_t chunk = 1u << 20;
        uint64_t off = 0;
        const uint8_t *sp = (const uint8_t *)src;
        while (off < b->bytes) {
            uint64_t n = b->bytes - off;
            if (n > chunk) n = chunk;
            staging_write_copy_locked(b->buffer, off, sp + off, (size_t)n);
            off += n;
        }
    }
    pthread_mutex_unlock(&g_lock);
}

static void vulkan_download(long handle, void *dst, uint64_t count, uint64_t elem_size) {
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    VulkanBuf *b = decode_buf_locked(handle, &idx);
    if (!b) { pthread_mutex_unlock(&g_lock); vulkan_fail("invalid GPU buffer handle"); return; }
    if (elem_size != 4 || count != b->count || count * elem_size != b->bytes) {
        pthread_mutex_unlock(&g_lock); vulkan_fail("GPU download length or element size mismatch"); return;
    }
    if (b->bytes == 0) { pthread_mutex_unlock(&g_lock); return; }
    drain_all_locked();
    b = &g_bufs[idx];
    if (buf_direct_coherent(b) && b->alloc_size >= b->bytes) {
        memcpy(dst, b->map, (size_t)b->bytes);
    } else {
        const uint64_t chunk = 1u << 20;
        uint64_t off = 0;
        uint8_t *dp = (uint8_t *)dst;
        while (off < b->bytes) {
            uint64_t n = b->bytes - off;
            if (n > chunk) n = chunk;
            staging_read_copy_locked(b->buffer, off, dp + off, (size_t)n);
            off += n;
        }
    }
    pthread_mutex_unlock(&g_lock);
}

static float vulkan_read_f32(long handle, uint64_t index) {
    float value = 0.0f;
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    VulkanBuf *b = decode_buf_locked(handle, &idx);
    if (!b) { pthread_mutex_unlock(&g_lock); vulkan_fail("invalid GPU buffer handle"); return 0.0f; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); vulkan_fail("GPU buffer index out of bounds"); return 0.0f; }
    drain_all_locked();
    b = &g_bufs[idx];
    if (buf_direct_coherent(b)) memcpy(&value, (uint8_t *)b->map + index * 4, 4);
    else staging_read_copy_locked(b->buffer, index * 4, &value, 4);
    pthread_mutex_unlock(&g_lock);
    return value;
}

static int32_t vulkan_read_i32(long handle, uint64_t index) {
    int32_t value = 0;
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    VulkanBuf *b = decode_buf_locked(handle, &idx);
    if (!b) { pthread_mutex_unlock(&g_lock); vulkan_fail("invalid GPU buffer handle"); return 0; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); vulkan_fail("GPU buffer index out of bounds"); return 0; }
    drain_all_locked();
    b = &g_bufs[idx];
    if (buf_direct_coherent(b)) memcpy(&value, (uint8_t *)b->map + index * 4, 4);
    else staging_read_copy_locked(b->buffer, index * 4, &value, 4);
    pthread_mutex_unlock(&g_lock);
    return value;
}

static uint32_t vulkan_read_u32(long handle, uint64_t index) {
    uint32_t value = 0;
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    VulkanBuf *b = decode_buf_locked(handle, &idx);
    if (!b) { pthread_mutex_unlock(&g_lock); vulkan_fail("invalid GPU buffer handle"); return 0; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); vulkan_fail("GPU buffer index out of bounds"); return 0; }
    drain_all_locked();
    b = &g_bufs[idx];
    if (buf_direct_coherent(b)) memcpy(&value, (uint8_t *)b->map + index * 4, 4);
    else staging_read_copy_locked(b->buffer, index * 4, &value, 4);
    pthread_mutex_unlock(&g_lock);
    return value;
}

static double vulkan_read_f64(long handle, uint64_t index) {
    double value = 0.0;
    pthread_mutex_lock(&g_lock);
    size_t idx = 0;
    VulkanBuf *b = decode_buf_locked(handle, &idx);
    if (!b) { pthread_mutex_unlock(&g_lock); vulkan_fail("invalid GPU buffer handle"); return 0.0; }
    if (index >= b->count) { pthread_mutex_unlock(&g_lock); vulkan_fail("GPU buffer index out of bounds"); return 0.0; }
    drain_all_locked();
    b = &g_bufs[idx];
    if (buf_direct_coherent(b)) memcpy(&value, (uint8_t *)b->map + index * 8, 8);
    else staging_read_copy_locked(b->buffer, index * 8, &value, 8);
    pthread_mutex_unlock(&g_lock);
    return value;
}

static void vulkan_launch(int kernel_id, const long *handles, int nbufs,
                          const uint64_t *slots, int nslots, long grid, long group) {
    pthread_mutex_lock(&g_lock);
    if (!g_ready || !g_context_ready) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("GPU runtime is not initialized");
        return;
    }
    if (kernel_id < 0 || kernel_id >= g_kernel_count) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("invalid GPU kernel id");
        return;
    }
    if (nbufs < 0 || nbufs > VULKAN_MAX_ARGS || nslots < nbufs || nslots < 0 || nslots > 4096) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("invalid GPU launch arguments");
        return;
    }
    if (grid < 0 || grid > 0x7FFFFFFFL || group < 0 || group > 0x7FFFFFFFL) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("invalid GPU launch grid or threadgroup size");
        return;
    }
    if ((uint64_t)nbufs + 1 > (uint64_t)g_binding_count) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("GPU kernel has too many buffer parameters for this Vulkan device");
        return;
    }
    if (group > 0 && (uint64_t)group > (uint64_t)g_max_group_x) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("GPU threadgroup size exceeds device limit");
        return;
    }
    VulkanBuf *bufs[VULKAN_MAX_ARGS];
    uint64_t max_bytes = 0;
    for (int i = 0; i < nbufs; i++) {
        VulkanBuf *b = decode_buf_locked(handles[i], NULL);
        if (!b) {
            pthread_mutex_unlock(&g_lock);
            vulkan_fail("invalid GPU buffer handle in launch");
            return;
        }
        bufs[i] = b;
        if (b->bytes > max_bytes) max_bytes = b->bytes;
    }
    uint32_t max_threads = g_max_group_x > 0 ? g_max_group_x : 1;
    uint32_t subgroup = g_subgroup > 0 ? g_subgroup : 32;
    // Auto grid matches Metal: enough threads for the largest buffer when it
    // holds 4-byte elements (the buffer byte size divided by four).
    long want = grid > 0 ? grid : (max_bytes > 0x7FFFFFFEULL ? 0x7FFFFFFFL : (long)((max_bytes + 3) / 4));
    long g;
    if (group > 0) {
        g = group;
    } else {
        uint32_t auto_g = 256;
        if (auto_g > max_threads) auto_g = max_threads;
        uint32_t aligned = (auto_g / subgroup) * subgroup;
        if (aligned == 0) aligned = subgroup;
        if (aligned > max_threads) aligned = max_threads;
        auto_g = aligned;
        if (want > 0 && (uint64_t)want < auto_g) {
            uint64_t w = (uint64_t)want;
            uint64_t rounded = ((w + subgroup - 1) / subgroup) * subgroup;
            if (rounded < subgroup) rounded = subgroup;
            if (rounded < auto_g) auto_g = (uint32_t)rounded;
        }
        if (auto_g < 1) auto_g = 1;
        g = (long)auto_g;
    }
    if (g < 1) g = 1;
    if ((uint64_t)g > (uint64_t)g_max_group_x) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("GPU threadgroup size exceeds device limit");
        return;
    }
    uint64_t total64;
    if (grid > 0) {
        total64 = (uint64_t)grid;
    } else {
        uint64_t w = want < 1 ? 1 : (uint64_t)want;
        if (w > 0x7FFFFFFFULL - (uint64_t)g) {
            pthread_mutex_unlock(&g_lock);
            vulkan_fail("GPU launch grid is too large");
            return;
        }
        total64 = ((w + (uint64_t)g - 1) / (uint64_t)g) * (uint64_t)g;
        if (total64 < (uint64_t)g) total64 = (uint64_t)g;
    }
    uint64_t groups64 = (total64 + (uint64_t)g - 1) / (uint64_t)g;
    if (groups64 < 1) groups64 = 1;
    if (groups64 > (uint64_t)g_max_grid_x) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("GPU launch grid is too large");
        return;
    }
    VkPipeline pipeline = get_pipeline_locked(kernel_id, (uint32_t)g);
    if (!g_batch) g_batch = new_batch_locked();
    VulkanBatch *bat = g_batch;
    int nscalars = nslots - nbufs;
    uint64_t args_bytes = (uint64_t)(nslots > 0 ? nslots : 1) * 8;
    VkBuffer arg_buf = 0;
    VkDeviceSize arg_off = 0;
    uint8_t *arg_map = args_chunk_alloc_locked(bat, args_bytes, &arg_buf, &arg_off);
    uint64_t *dst = (uint64_t *)arg_map;
    for (int j = 0; j < nscalars; j++) dst[j] = slots[j];
    for (int i = 0; i < nbufs; i++) dst[nscalars + i] = bufs[i]->count;
    VkDescriptorSet set = alloc_descriptor_set_locked(bat);
    VkDescriptorBufferInfo infos[VULKAN_MAX_ARGS + 1];
    VkWriteDescriptorSet writes[VULKAN_MAX_ARGS + 1];
    memset(infos, 0, sizeof(infos));
    memset(writes, 0, sizeof(writes));
    int nwrites = 0;
    for (int i = 0; i < nbufs; i++) {
        infos[i].buffer = bufs[i]->buffer;
        infos[i].offset = 0;
        infos[i].range = bufs[i]->bytes > 0 ? bufs[i]->bytes : 1;
        writes[nwrites].sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET;
        writes[nwrites].dstSet = set;
        writes[nwrites].dstBinding = (uint32_t)i;
        writes[nwrites].dstArrayElement = 0;
        writes[nwrites].descriptorCount = 1;
        writes[nwrites].descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
        writes[nwrites].pBufferInfo = &infos[i];
        nwrites++;
    }
    infos[nbufs].buffer = arg_buf;
    infos[nbufs].offset = arg_off;
    infos[nbufs].range = args_bytes;
    writes[nwrites].sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET;
    writes[nwrites].dstSet = set;
    writes[nwrites].dstBinding = (uint32_t)nbufs;
    writes[nwrites].dstArrayElement = 0;
    writes[nwrites].descriptorCount = 1;
    writes[nwrites].descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
    writes[nwrites].pBufferInfo = &infos[nbufs];
    nwrites++;
    g_vk.vkUpdateDescriptorSets(g_device, (uint32_t)nwrites, writes, 0, NULL);
    if (bat->launch_count > 0) {
        VkMemoryBarrier mb;
        memset(&mb, 0, sizeof(mb));
        mb.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER;
        mb.srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT;
        mb.dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT;
        g_vk.vkCmdPipelineBarrier(bat->cmd, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                                  VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, 0, 1, &mb, 0, NULL, 0, NULL);
    }
    g_vk.vkCmdBindPipeline(bat->cmd, VK_PIPELINE_BIND_POINT_COMPUTE, pipeline);
    g_vk.vkCmdBindDescriptorSets(bat->cmd, VK_PIPELINE_BIND_POINT_COMPUTE, g_pipeline_layout,
                                 0, 1, &set, 0, NULL);
    g_vk.vkCmdDispatch(bat->cmd, (uint32_t)groups64, 1, 1);
    bat->launch_count++;
    pthread_mutex_unlock(&g_lock);
}

static void vulkan_sync(void) {
    pthread_mutex_lock(&g_lock);
    if (g_context_ready) drain_all_locked();
    pthread_mutex_unlock(&g_lock);
}

static int64_t vulkan_submit(void) {
    pthread_mutex_lock(&g_lock);
    if (!g_ready || !g_context_ready || !g_batch || g_batch->launch_count == 0) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    int slot = -1;
    for (int i = 0; i < VULKAN_MAX_FUTURES; i++) {
        if (!g_futures[i].used || g_futures[i].reusable) { slot = i; break; }
    }
    if (slot < 0) {
        for (int i = 0; i < VULKAN_MAX_FUTURES; i++) {
            if (g_futures[i].used && g_futures[i].finished) { slot = i; break; }
        }
    }
    if (slot < 0) {
        slot = 0;
        VulkanFuture *old = &g_futures[0];
        if (old->batch) {
            if (!wait_batch_fence_locked(old->batch)) {
                pthread_mutex_unlock(&g_lock);
                vulkan_fail("Vulkan future wait failed");
                return 0;
            }
            finalize_future_locked(old);
        }
    }
    VulkanBatch *b = g_batch;
    g_batch = NULL;
    finish_batch_recording_locked(b);
    VkSubmitInfo si;
    memset(&si, 0, sizeof(si));
    si.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO;
    si.commandBufferCount = 1;
    si.pCommandBuffers = &b->cmd;
    VkResult r = g_vk.vkQueueSubmit(g_queue, 1, &si, b->fence);
    if (r != VK_SUCCESS) {
        pthread_mutex_unlock(&g_lock);
        vulkan_fail("Vulkan queue submission failed (code %d)", r);
        return 0;
    }
    VulkanFuture *f = &g_futures[slot];
    uint32_t gen = f->gen + 1;
    if (gen == 0 || gen > 0x7FFFFFFFU) gen = 1;
    memset(f, 0, sizeof(*f));
    f->used = 1;
    f->gen = gen;
    f->batch = b;
    int64_t token = (int64_t)(((uint64_t)gen << 16) | (uint64_t)(slot + 1));
    pthread_mutex_unlock(&g_lock);
    return token;
}

static int32_t vulkan_future_wait(int64_t token) {
    if (token == 0) return 1;
    pthread_mutex_lock(&g_lock);
    VulkanFuture *f = future_decode_locked(token);
    if (!f) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    if (!f->finished && f->batch) {
        if (!wait_batch_fence_locked(f->batch)) {
            pthread_mutex_unlock(&g_lock);
            vulkan_fail("Vulkan future wait failed");
            return 0;
        }
        finalize_future_locked(f);
    }
    int32_t ok = f->failed ? 0 : 1;
    if (ok) {
        g_last_gpu_ns = f->gpu_ns;
        f->reusable = 1;
    }
    pthread_mutex_unlock(&g_lock);
    return ok;
}

static int32_t vulkan_future_done(int64_t token) {
    if (token == 0) return 1;
    pthread_mutex_lock(&g_lock);
    VulkanFuture *f = future_decode_locked(token);
    if (!f) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    if (!f->finished && f->batch) {
        VkResult q = g_vk.vkGetFenceStatus(g_device, f->batch->fence);
        if (q == VK_SUCCESS) {
            finalize_future_locked(f);
        } else if (q != VK_NOT_READY) {
            f->failed = 1;
            f->finished = 1;
            destroy_batch_locked(f->batch);
            f->batch = NULL;
            pthread_mutex_unlock(&g_lock);
            return 0;
        }
    }
    int32_t ok = f->finished && !f->failed ? 1 : 0;
    if (ok) g_last_gpu_ns = f->gpu_ns;
    pthread_mutex_unlock(&g_lock);
    return ok;
}

static int64_t vulkan_future_gpu_ns(int64_t token) {
    if (token == 0) return 0;
    pthread_mutex_lock(&g_lock);
    VulkanFuture *f = future_decode_locked(token);
    if (!f) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    if (!f->finished && f->batch) {
        VkResult q = g_vk.vkGetFenceStatus(g_device, f->batch->fence);
        if (q == VK_SUCCESS) finalize_future_locked(f);
        else if (q != VK_NOT_READY) {
            f->failed = 1;
            f->finished = 1;
            destroy_batch_locked(f->batch);
            f->batch = NULL;
        }
    }
    int64_t ns = (f->finished && !f->failed) ? (int64_t)f->gpu_ns : 0;
    pthread_mutex_unlock(&g_lock);
    return ns;
}

static int64_t vulkan_last_gpu_ns(void) {
    pthread_mutex_lock(&g_lock);
    int64_t ns = (int64_t)g_last_gpu_ns;
    pthread_mutex_unlock(&g_lock);
    return ns;
}

static uint64_t vulkan_bytes(long handle) {
    pthread_mutex_lock(&g_lock);
    VulkanBuf *b = decode_buf_locked(handle, NULL);
    uint64_t bytes = b ? b->bytes : 0;
    pthread_mutex_unlock(&g_lock);
    return bytes;
}

static void vulkan_cleanup(void) {
    if (gpu_disabled_env()) return;
    pthread_mutex_lock(&g_lock);
    if (g_context_ready) drain_all_locked();
    pthread_mutex_unlock(&g_lock);
}

static void destroy_context_locked(void) {
    if (!g_device) return;
    // All transient batches must be gone before destroying their pools.
    if (g_batch) {
        destroy_batch_locked(g_batch);
        g_batch = NULL;
    }
    for (int i = 0; i < VULKAN_MAX_FUTURES; i++) {
        if (g_futures[i].batch) {
            destroy_batch_locked(g_futures[i].batch);
            g_futures[i].batch = NULL;
        }
    }
    for (int i = 0; i < g_pipe_count; i++) {
        if (g_pipes[i].pipeline) g_vk.vkDestroyPipeline(g_device, g_pipes[i].pipeline, NULL);
    }
    free(g_pipes);
    g_pipes = NULL;
    g_pipe_count = 0;
    g_pipe_cap = 0;
    if (g_shader_module) {
        g_vk.vkDestroyShaderModule(g_device, g_shader_module, NULL);
        g_shader_module = 0;
    }
    const char *cache_path = getenv("FLUX_VULKAN_PIPELINE_CACHE");
    if (g_pipeline_cache) {
        pipeline_cache_save_locked(cache_path);
        if (g_vk.vkDestroyPipelineCache) g_vk.vkDestroyPipelineCache(g_device, g_pipeline_cache, NULL);
        g_pipeline_cache = 0;
    }
    if (g_scratch_cmd) {
        g_vk.vkFreeCommandBuffers(g_device, g_scratch_pool, 1, &g_scratch_cmd);
        g_scratch_cmd = NULL;
    }
    if (g_scratch_fence) {
        g_vk.vkDestroyFence(g_device, g_scratch_fence, NULL);
        g_scratch_fence = 0;
    }
    if (g_scratch_pool) { g_vk.vkDestroyCommandPool(g_device, g_scratch_pool, NULL); g_scratch_pool = 0; }
    if (g_cmd_pool) { g_vk.vkDestroyCommandPool(g_device, g_cmd_pool, NULL); g_cmd_pool = 0; }
    if (g_pipeline_layout) { g_vk.vkDestroyPipelineLayout(g_device, g_pipeline_layout, NULL); g_pipeline_layout = 0; }
    if (g_desc_layout) { g_vk.vkDestroyDescriptorSetLayout(g_device, g_desc_layout, NULL); g_desc_layout = 0; }
    for (size_t i = 0; i < g_buf_count; i++) {
        if (g_bufs[i].live) {
            destroy_buffer_obj_locked(g_bufs[i].buffer, g_bufs[i].mem, g_bufs[i].map);
            g_bufs[i].live = 0;
        }
    }
    free(g_bufs);
    g_bufs = NULL;
    g_buf_count = 0;
    g_buf_cap = 0;
    free(g_free_slots);
    g_free_slots = NULL;
    g_free_len = 0;
    g_free_cap = 0;
    g_vk.vkDestroyDevice(g_device, NULL);
    g_device = NULL;
    g_queue = NULL;
    g_context_ready = 0;
    g_ready = 0;
    free(g_kernel_meta);
    g_kernel_meta = NULL;
    free(g_spirv_words);
    g_spirv_words = NULL;
    g_spirv_word_count = 0;
    g_kernel_count = 0;
    memset(g_futures, 0, sizeof(g_futures));
    g_last_gpu_ns = 0;
}

static void __attribute__((destructor)) flux_vulkan_shutdown(void) {
    pthread_mutex_lock(&g_lock);
    if (g_device) {
        if (g_context_ready) {
            // drain_all_locked uses the device; wait for pending work first.
            drain_all_locked();
        }
        destroy_context_locked();
    }
    free(g_kernel_meta);
    g_kernel_meta = NULL;
    free(g_spirv_words);
    g_spirv_words = NULL;
    if (g_instance && g_vk.vkDestroyInstance) {
        g_vk.vkDestroyInstance(g_instance, NULL);
    }
    g_instance = NULL;
    if (g_lib) dlclose(g_lib);
    g_lib = NULL;
    pthread_mutex_unlock(&g_lock);
}

const FluxGpuBackendOps flux_gpu_backend_vulkan_ops = {
    .kind = FLUX_GPU_BACKEND_VULKAN,
    .name = "vulkan",
    .available = vulkan_available,
    .device_count = vulkan_device_count,
    .select_device = vulkan_select_device,
    .device_index = vulkan_device_index,
    .caps = vulkan_caps,
    .init_text = vulkan_init_text,
    .init_binary = vulkan_init_binary,
    .alloc = vulkan_alloc,
    .free = vulkan_free,
    .fill_f32 = vulkan_fill_f32,
    .fill_f64 = vulkan_fill_f64,
    .fill_i32 = vulkan_fill_i32,
    .fill_u32 = vulkan_fill_u32,
    .read_f32 = vulkan_read_f32,
    .read_f64 = vulkan_read_f64,
    .read_i32 = vulkan_read_i32,
    .read_u32 = vulkan_read_u32,
    .write_f32 = vulkan_write_f32,
    .write_f64 = vulkan_write_f64,
    .write_i32 = vulkan_write_i32,
    .write_u32 = vulkan_write_u32,
    .upload = vulkan_upload,
    .download = vulkan_download,
    .launch = vulkan_launch,
    .sync = vulkan_sync,
    .submit = vulkan_submit,
    .future_wait = vulkan_future_wait,
    .future_done = vulkan_future_done,
    .future_gpu_ns = vulkan_future_gpu_ns,
    .last_gpu_ns = vulkan_last_gpu_ns,
    .bytes = vulkan_bytes,
    .cleanup = vulkan_cleanup,
    .validate_init_text = vulkan_validate_text_init,
    .validate_init_binary = vulkan_validate_binary_init,
    .sched_ops = NULL,
};

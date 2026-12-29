// Copyright 2026 Amazon.com, Inc. or its affiliates. All Rights Reserved.
// SPDX-License-Identifier: Apache-2.0

//! Intel TDX guest boot support.

pub(crate) mod boot;
pub(crate) mod hob;

/// Ordered host-side phases of a TDX launch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TdxLaunchStage {
    /// Before KVM creates a TD.
    #[default]
    Created,
    /// `KVM_TDX_INIT_VM` has completed.
    VmInitialized,
    /// vCPUs were created after enabling split irqchip.
    VcpusCreated,
    /// Every vCPU was given its module-defined CPUID before TDX initialization.
    VcpusConfigured,
    /// Every vCPU was TDX-initialized.
    VcpusInitialized,
    /// All measured firmware and initial handoff pages were installed.
    InitialMemoryInitialized,
    /// `KVM_TDX_FINALIZE_VM` succeeded.
    Finalized,
}

/// Internal error for violating the TDX launch ordering.
#[derive(Debug, thiserror::Error, displaydoc::Display, PartialEq, Eq)]
pub(crate) enum TdxLaunchOrderError {
    /// Invalid TDX launch transition: {from:?} -> {to:?}.
    InvalidTransition {
        /// Current launch phase.
        from: TdxLaunchStage,
        /// Requested launch phase.
        to: TdxLaunchStage,
    },
}

/// Small launch-order guard used by the TDX-specific builder.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TdxLaunchSequence {
    stage: TdxLaunchStage,
}

impl TdxLaunchSequence {
    /// Advance to the next ABI-permitted TDX launch phase.
    pub fn advance(&mut self, next: TdxLaunchStage) -> Result<(), TdxLaunchOrderError> {
        let valid = matches!(
            (self.stage, next),
            (TdxLaunchStage::Created, TdxLaunchStage::VmInitialized)
                | (TdxLaunchStage::VmInitialized, TdxLaunchStage::VcpusCreated)
                | (
                    TdxLaunchStage::VcpusCreated,
                    TdxLaunchStage::VcpusConfigured
                )
                | (
                    TdxLaunchStage::VcpusConfigured,
                    TdxLaunchStage::VcpusInitialized
                )
                | (
                    TdxLaunchStage::VcpusInitialized,
                    TdxLaunchStage::InitialMemoryInitialized
                )
                | (
                    TdxLaunchStage::InitialMemoryInitialized,
                    TdxLaunchStage::Finalized
                )
        );
        if !valid {
            return Err(TdxLaunchOrderError::InvalidTransition {
                from: self.stage,
                to: next,
            });
        }
        self.stage = next;
        Ok(())
    }

    /// Whether the TD has reached the finalized state and may be run.
    pub fn is_finalized(&self) -> bool {
        self.stage == TdxLaunchStage::Finalized
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tdx_launch_must_initialize_vcpus_and_memory_before_finalize() {
        let mut launch = TdxLaunchSequence::default();
        launch.advance(TdxLaunchStage::VmInitialized).unwrap();
        assert_eq!(
            launch.advance(TdxLaunchStage::Finalized),
            Err(TdxLaunchOrderError::InvalidTransition {
                from: TdxLaunchStage::VmInitialized,
                to: TdxLaunchStage::Finalized,
            })
        );
        launch.advance(TdxLaunchStage::VcpusCreated).unwrap();
        launch.advance(TdxLaunchStage::VcpusConfigured).unwrap();
        launch.advance(TdxLaunchStage::VcpusInitialized).unwrap();
        launch
            .advance(TdxLaunchStage::InitialMemoryInitialized)
            .unwrap();
        launch.advance(TdxLaunchStage::Finalized).unwrap();
        assert!(launch.is_finalized());
    }
}
pub(crate) mod tdvf;

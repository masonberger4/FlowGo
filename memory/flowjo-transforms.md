# FlowJo axis transforms

## Measured in FlowJo 10.10.1 workspaces
- Only transforms:biex, transforms:linear and transforms:log occur. Each has one data-type:parameter child naming its parameter.
- The Cytometer element holds the defaults. A8: transformType="BIEX" widthBasis="-100" extraNegs="0" logMin="1" logMax="262144", with Rules "Log Parameters (H) -> Log" (offset 1, decades 5) and "Log Parameters (A) -> Biex" (maxRange 9999999.999999998, width -100, pos 5). ZE5: transformType="BIEX" widthBasis="-10" linMax=logMax="214748", no Rules. Transform elements inside Rules have no parameter child; they are defaults, not a sample's axes.
- A8: fluorescence areas (-A) are biex with those defaults, heights (-H) are log, scatter, light loss and the parameters without a suffix (Time, Row, Column and the like) are linear, and imaging areas are biex with maxRange=2147483648 pos=8.3319298656. Heights of the imaging parameters are log too. $PnR is 2^31 on areas and 65536 on heights.
- FlowJo gave the A8 scatter areas one linear range for the whole plate, far narrower than $PnR, not a range per sample.
- ZE5: fluorescence is biex with maxRange=214748 width=-10 pos=4.3319291278; others are linear from 0 to 214748.
- FlowJo writes attribute numbers as the shortest decimal that reads back to the same double, never with an exponent; Rust's default float formatting does the same. Attribute order: linear minRange, maxRange, gain; log offset, decades; biex length, maxRange, neg, width, pos.
- FlowJo's gate rule on a log axis is unchecked: no gate in the data uses one.

## From documentation and open-source readers
- FlowJo v10 docs name seven scales (linear, log, Biex, ArcSinh, Hyperlog, Logicle, Miltenyi) and say Biex and Miltenyi use a lookup table while ArcSinh, Logicle and Hyperlog use an equation: https://docs.flowjo.com/?p=11644. v11 docs name Linear, Log, Biex, ArcTanh, ArcSinh: https://flowjo.com/docs/flowjo11/graphs-and-gating/transforms. Neither gives formulas.
- CytoML (winFlowJoWorkspace.hpp) reads linear, log, biex, logicle and fasinh. Log is (log10(x) - log10(offset)) / decades; fasinh uses length, maxRange, T, A, M; a logicle element is read as FlowJo's biex table with pos=M, neg=A, widthBasis=-10^(2W), maxValue=T. FlowKit 1.3.2 reads logicle as the exact Gating-ML Logicle, so the two disagree. Neither reads hyperlog or miltenyi.
- FlowJo's transform elements use the Gating-ML 2.0 transformations namespace.
- FlowJo's biex table is a Logicle curve built on 4097 steps and normalized differently, so it differs from the exact Logicle by about 0.1% in data value.
